use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use reqwest::{Method, Version};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xmres_core::request::{NormalizedBody, normalize_request};
use xmres_core::{
    AuthConfig, ExecutionResult, HttpMethod, HttpOptions, MultipartField, RequestSpec,
    ResponseData, RetryBackoff, RetryPolicy, TimingBreakdown,
};

pub mod oauth2;

/// Default response body buffer cap (10 MB) to prevent unbounded memory growth.
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    pub max_response_bytes: usize,
    pub cookie_jar: bool,
    pub proxy_url: Option<String>,
    pub follow_redirects: bool,
    pub max_redirects: usize,
    pub insecure_tls: bool,
    pub ca_cert_path: Option<String>,
    pub connect_timeout_ms: Option<u64>,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            cookie_jar: false,
            proxy_url: None,
            follow_redirects: true,
            max_redirects: 10,
            insecure_tls: false,
            ca_cert_path: None,
            connect_timeout_ms: None,
        }
    }
}

impl HttpClientConfig {
    pub fn from_options(opts: &HttpOptions) -> Self {
        Self {
            max_response_bytes: opts
                .max_response_bytes
                .unwrap_or(DEFAULT_MAX_RESPONSE_BYTES),
            cookie_jar: opts.cookie_jar,
            proxy_url: opts.proxy_url.clone(),
            follow_redirects: opts.follow_redirects.unwrap_or(true),
            max_redirects: opts.max_redirects.unwrap_or(10),
            insecure_tls: opts.insecure_tls,
            ca_cert_path: opts.ca_cert_path.clone(),
            connect_timeout_ms: opts.connect_timeout_ms,
        }
    }
}

/// Transport boundary for executing HTTP requests (enables mocking and middleware).
pub trait HttpTransport: Send + Sync {
    fn execute<'a>(
        &'a self,
        req: &'a RequestSpec,
        default_timeout_ms: u64,
        cancel: CancellationToken,
    ) -> Pin<Box<dyn Future<Output = ExecutionResult> + Send + 'a>>;
}

#[derive(Debug, Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    config: HttpClientConfig,
    oauth_cache: Arc<Mutex<oauth2::OAuthTokenCache>>,
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpClient {
    pub fn try_new(config: HttpClientConfig) -> Result<Self, String> {
        let mut builder = reqwest::Client::builder().use_rustls_tls();

        if config.cookie_jar {
            builder = builder.cookie_store(true);
        }
        if let Some(proxy_url) = &config.proxy_url
            && !proxy_url.trim().is_empty()
        {
            let proxy = reqwest::Proxy::all(proxy_url)
                .map_err(|e| format!("invalid proxy `{proxy_url}`: {e}"))?;
            builder = builder.proxy(proxy);
        }
        let redirect_policy = if !config.follow_redirects {
            reqwest::redirect::Policy::none()
        } else {
            reqwest::redirect::Policy::limited(config.max_redirects)
        };
        builder = builder.redirect(redirect_policy);

        if config.insecure_tls {
            builder = builder.danger_accept_invalid_certs(true);
        }
        if let Some(ca_path) = &config.ca_cert_path
            && !ca_path.trim().is_empty()
        {
            let pem = std::fs::read(ca_path)
                .map_err(|e| format!("failed reading CA cert `{ca_path}`: {e}"))?;
            let cert = reqwest::Certificate::from_pem(&pem)
                .map_err(|e| format!("invalid PEM CA cert `{ca_path}`: {e}"))?;
            builder = builder.add_root_certificate(cert);
        }
        if let Some(ct_ms) = config.connect_timeout_ms {
            builder = builder.connect_timeout(Duration::from_millis(ct_ms.max(1)));
        }

        let client = builder
            .build()
            .map_err(|e| format!("reqwest client initialization failed: {e}"))?;
        Ok(Self {
            client,
            config,
            oauth_cache: Arc::new(Mutex::new(Default::default())),
        })
    }

    pub fn new() -> Self {
        Self::try_new(HttpClientConfig::default()).expect("reqwest client initialization")
    }

    pub fn with_config(config: HttpClientConfig) -> Self {
        Self::try_new(config).expect("reqwest client initialization")
    }

    pub fn from_options(opts: &HttpOptions) -> Result<Self, String> {
        Self::try_new(HttpClientConfig::from_options(opts))
    }

    pub async fn execute(
        &self,
        req: &RequestSpec,
        default_timeout_ms: u64,
        cancel: CancellationToken,
    ) -> ExecutionResult {
        let Some(policy) = &req.retry else {
            return self.execute_once(req, default_timeout_ms, cancel).await;
        };

        let max_attempts = policy.attempts.max(1);
        let mut last_result = None;

        for attempt in 1..=max_attempts {
            let res = self
                .execute_once(req, default_timeout_ms, cancel.clone())
                .await;

            let should_retry = attempt < max_attempts
                && !cancel.is_cancelled()
                && should_retry_result(&res, policy);

            if !should_retry {
                return res;
            }
            last_result = Some(res);

            let delay_ms = compute_backoff_ms(policy, attempt);
            let sleep = tokio::time::sleep(Duration::from_millis(delay_ms));
            tokio::select! {
                _ = cancel.cancelled() => {
                    return cancelled_result(
                        Uuid::new_v4(),
                        Utc::now(),
                        req,
                        req.url.clone(),
                        Instant::now(),
                    );
                }
                _ = sleep => {}
            }
        }

        last_result.expect("at least one attempt executed")
    }

    async fn execute_once(
        &self,
        req: &RequestSpec,
        default_timeout_ms: u64,
        cancel: CancellationToken,
    ) -> ExecutionResult {
        let id = Uuid::new_v4();
        let timestamp = Utc::now();
        let timeout_ms = req.timeout_ms.unwrap_or(default_timeout_ms).max(1);

        let mut req_for_exec = std::borrow::Cow::Borrowed(req);
        if matches!(req.auth, AuthConfig::OAuth2 { .. }) {
            match oauth2::resolve_oauth2_token(&self.client, &self.oauth_cache, &req.auth, &cancel).await {
                Ok(Some(token)) => {
                    let mut owned = req.clone();
                    if let AuthConfig::OAuth2 { access_token, .. } = &mut owned.auth {
                        *access_token = Some(token);
                    }
                    req_for_exec = std::borrow::Cow::Owned(owned);
                }
                Ok(None) => {}
                Err(e) => {
                    return ExecutionResult {
                        id,
                        timestamp,
                        request_id: Some(req.id.clone()),
                        request_name: req.name.clone(),
                        method: req.method,
                        resolved_url: req.url.clone(),
                        response: None,
                        error: Some(e),
                        assertions: Vec::new(),
                        duration_ms: 0,
                    };
                }
            }
        }

        let normalized = normalize_request(&req_for_exec);

        let method = to_reqwest_method(normalized.method);
        let mut builder = self
            .client
            .request(method, &normalized.url)
            .timeout(Duration::from_millis(timeout_ms));

        if !normalized.query.is_empty() {
            builder = builder.query(&normalized.query);
        }

        for (k, v) in &normalized.headers {
            builder = builder.header(k, v);
        }

        if let Some((username, password)) = &normalized.basic_auth {
            builder = builder.basic_auth(username, Some(password));
        }

        match normalized.body {
            NormalizedBody::None => {}
            NormalizedBody::Text(body) => {
                builder = builder.body(body);
            }
            NormalizedBody::FormUrlEncoded(pairs) => {
                builder = builder.form(&pairs);
            }
            NormalizedBody::Multipart(fields) => match encode_multipart(&fields).await {
                Ok((boundary, bytes)) => {
                    builder = builder
                        .header(
                            "Content-Type",
                            format!("multipart/form-data; boundary={boundary}"),
                        )
                        .body(bytes);
                }
                Err(e) => {
                    return ExecutionResult {
                        id,
                        timestamp,
                        request_id: Some(req.id.clone()),
                        request_name: req.name.clone(),
                        method: req.method,
                        resolved_url: req.url.clone(),
                        response: None,
                        error: Some(format!("multipart error: {e}")),
                        assertions: Vec::new(),
                        duration_ms: 0,
                    };
                }
            },
        }

        let built = match builder.build() {
            Ok(r) => r,
            Err(e) => {
                return ExecutionResult {
                    id,
                    timestamp,
                    request_id: Some(req.id.clone()),
                    request_name: req.name.clone(),
                    method: req.method,
                    resolved_url: req.url.clone(),
                    response: None,
                    error: Some(format!("invalid request: {e}")),
                    assertions: Vec::new(),
                    duration_ms: 0,
                };
            }
        };

        let resolved_url = built.url().to_string();
        let started = Instant::now();

        let resp_res = tokio::select! {
            _ = cancel.cancelled() => {
                return cancelled_result(id, timestamp, req, resolved_url, started);
            }
            res = self.client.execute(built) => res,
        };

        let mut resp = match resp_res {
            Ok(r) => r,
            Err(e) => {
                let msg = if e.is_timeout() {
                    format!("request timed out after {timeout_ms}ms")
                } else if e.is_connect() {
                    format!("connection error: {e}")
                } else {
                    format!("http error: {e}")
                };
                return ExecutionResult {
                    id,
                    timestamp,
                    request_id: Some(req.id.clone()),
                    request_name: req.name.clone(),
                    method: req.method,
                    resolved_url,
                    response: None,
                    error: Some(msg),
                    assertions: Vec::new(),
                    duration_ms: started.elapsed().as_millis() as u64,
                };
            }
        };

        let ttfb_ms = started.elapsed().as_millis() as u64;
        let status = resp.status().as_u16();
        let status_text = resp.status().canonical_reason().unwrap_or("").to_string();
        let protocol = format_version(resp.version());
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("<binary>").to_string()))
            .collect();
        let cookies: Vec<String> = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok().map(ToString::to_string))
            .collect();

        // Stream response body with cancellation support and max size protection.
        let max_bytes = self.config.max_response_bytes;
        let mut body_bytes = Vec::new();
        let mut truncated = false;

        loop {
            let next_chunk = tokio::select! {
                _ = cancel.cancelled() => {
                    return cancelled_result(id, timestamp, req, resolved_url, started);
                }
                chunk = resp.chunk() => chunk,
            };

            match next_chunk {
                Ok(Some(chunk)) => {
                    if body_bytes.len() + chunk.len() > max_bytes {
                        let remaining = max_bytes.saturating_sub(body_bytes.len());
                        body_bytes.extend_from_slice(&chunk[..remaining]);
                        truncated = true;
                        break;
                    }
                    body_bytes.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    return ExecutionResult {
                        id,
                        timestamp,
                        request_id: Some(req.id.clone()),
                        request_name: req.name.clone(),
                        method: req.method,
                        resolved_url,
                        response: None,
                        error: Some(format!("failed reading response body: {e}")),
                        assertions: Vec::new(),
                        duration_ms: started.elapsed().as_millis() as u64,
                    };
                }
            }
        }

        let duration_ms = started.elapsed().as_millis() as u64;
        let download_ms = duration_ms.saturating_sub(ttfb_ms);
        let size_bytes = body_bytes.len();

        ExecutionResult {
            id,
            timestamp,
            request_id: Some(req.id.clone()),
            request_name: req.name.clone(),
            method: req.method,
            resolved_url,
            response: Some(ResponseData {
                status,
                status_text,
                headers,
                body: body_bytes,
                size_bytes,
                duration_ms,
                ttfb_ms: Some(ttfb_ms),
                timing: Some(TimingBreakdown {
                    dns_ms: None,
                    connect_ms: None,
                    tls_ms: None,
                    ttfb_ms: Some(ttfb_ms),
                    download_ms: Some(download_ms),
                    total_ms: duration_ms,
                }),
                truncated,
                protocol,
                cookies,
            }),
            error: None,
            assertions: Vec::new(),
            duration_ms,
        }
    }
}

impl HttpTransport for HttpClient {
    fn execute<'a>(
        &'a self,
        req: &'a RequestSpec,
        default_timeout_ms: u64,
        cancel: CancellationToken,
    ) -> Pin<Box<dyn Future<Output = ExecutionResult> + Send + 'a>> {
        Box::pin(HttpClient::execute(self, req, default_timeout_ms, cancel))
    }
}

fn should_retry_result(res: &ExecutionResult, policy: &RetryPolicy) -> bool {
    if let Some(resp) = &res.response {
        return policy.retry_on.contains(&resp.status);
    }
    if res.error.as_deref() == Some("request cancelled") {
        return false;
    }
    policy.retry_on_network_error
}

fn compute_backoff_ms(policy: &RetryPolicy, attempt: u32) -> u64 {
    let base = policy.base_delay_ms.max(10);
    match policy.backoff {
        RetryBackoff::Fixed => base,
        RetryBackoff::Exponential => {
            let shift = attempt.saturating_sub(1).min(10);
            base.saturating_mul(1u64 << shift).min(30_000)
        }
    }
}

/// Encodes `MultipartField` entries into an RFC 7578 `multipart/form-data` payload.
async fn encode_multipart(fields: &[MultipartField]) -> Result<(String, Vec<u8>), String> {
    let boundary = format!("----xmresBoundary{}", Uuid::new_v4().simple());
    let mut body = Vec::new();

    for field in fields {
        if !field.enabled || field.name.is_empty() {
            continue;
        }
        let safe_name = field.name.replace(['"', '\r', '\n'], "_");
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());

        if field.is_file {
            let path = Path::new(&field.value);
            let bytes = tokio::fs::read(path)
                .await
                .map_err(|e| format!("failed reading upload file `{}`: {e}", field.value))?;
            let filename = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file")
                .replace(['"', '\r', '\n'], "_");
            let ct = field
                .content_type
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| guess_mime_from_ext(path));

            body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{safe_name}\"; filename=\"{filename}\"\r\nContent-Type: {ct}\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(&bytes);
            body.extend_from_slice(b"\r\n");
        } else {
            body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{safe_name}\"\r\n").as_bytes(),
            );
            if let Some(ct) = field
                .content_type
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                body.extend_from_slice(format!("Content-Type: {ct}\r\n").as_bytes());
            }
            body.extend_from_slice(b"\r\n");
            body.extend_from_slice(field.value.as_bytes());
            body.extend_from_slice(b"\r\n");
        }
    }

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok((boundary, body))
}

fn guess_mime_from_ext(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("json") => "application/json",
        Some("txt" | "log") => "text/plain",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("xml") => "application/xml",
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

fn cancelled_result(
    id: Uuid,
    timestamp: chrono::DateTime<Utc>,
    req: &RequestSpec,
    resolved_url: String,
    started: Instant,
) -> ExecutionResult {
    ExecutionResult {
        id,
        timestamp,
        request_id: Some(req.id.clone()),
        request_name: req.name.clone(),
        method: req.method,
        resolved_url,
        response: None,
        error: Some("request cancelled".to_string()),
        assertions: Vec::new(),
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

fn to_reqwest_method(method: HttpMethod) -> Method {
    match method {
        HttpMethod::Get => Method::GET,
        HttpMethod::Post => Method::POST,
        HttpMethod::Put => Method::PUT,
        HttpMethod::Patch => Method::PATCH,
        HttpMethod::Delete => Method::DELETE,
        HttpMethod::Head => Method::HEAD,
        HttpMethod::Options => Method::OPTIONS,
    }
}

fn format_version(v: Version) -> String {
    match v {
        Version::HTTP_09 => "HTTP/0.9",
        Version::HTTP_10 => "HTTP/1.0",
        Version::HTTP_11 => "HTTP/1.1",
        Version::HTTP_2 => "HTTP/2",
        Version::HTTP_3 => "HTTP/3",
        _ => "HTTP",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::matchers::{header, header_exists, method, path, query_param};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};
    use xmres_core::{AuthConfig, KeyValue, RequestBody};

    #[tokio::test]
    async fn executes_get_and_post_against_mock_server() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/users"))
            .and(query_param("page", "1"))
            .and(header("authorization", "Bearer tok123"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"ok": true})))
            .mount(&server)
            .await;

        let client = HttpClient::new();
        let req = RequestSpec {
            method: HttpMethod::Get,
            url: format!("{}/users", server.uri()),
            query: vec![KeyValue::new("page", "1")],
            auth: AuthConfig::Bearer {
                token: "tok123".into(),
            },
            ..Default::default()
        };

        let res = client.execute(&req, 5000, CancellationToken::new()).await;
        assert!(res.error.is_none());
        let resp = res.response.unwrap();
        assert_eq!(resp.status, 200);
        assert!(resp.ttfb_ms.is_some());
        assert!(!resp.truncated);
        assert!(resp.body_text().contains("true"));
    }

    #[tokio::test]
    async fn uploads_multipart_fields_and_files() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/upload"))
            .and(header_exists("content-type"))
            .respond_with(|req: &Request| {
                let ct = req
                    .headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let body = String::from_utf8_lossy(&req.body);
                if ct.starts_with("multipart/form-data; boundary=")
                    && body.contains("name=\"note\"")
                    && body.contains("hello upload")
                    && body.contains("filename=\"sample.txt\"")
                    && body.contains("file-contents-123")
                {
                    ResponseTemplate::new(201).set_body_string("uploaded")
                } else {
                    ResponseTemplate::new(400).set_body_string(format!("bad body: {body}"))
                }
            })
            .mount(&server)
            .await;

        let tmp_dir = std::env::temp_dir().join(format!("xmres-mp-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let file_path = tmp_dir.join("sample.txt");
        std::fs::write(&file_path, b"file-contents-123").unwrap();

        let client = HttpClient::new();
        let req = RequestSpec {
            method: HttpMethod::Post,
            url: format!("{}/upload", server.uri()),
            body: RequestBody::Multipart(vec![
                MultipartField::text("note", "hello upload"),
                MultipartField::file("attachment", file_path.display().to_string()),
            ]),
            ..Default::default()
        };

        let res = client.execute(&req, 5000, CancellationToken::new()).await;
        let _ = std::fs::remove_dir_all(&tmp_dir);
        assert!(res.error.is_none(), "{:?}", res.error);
        assert_eq!(res.response.unwrap().status, 201);
    }

    #[tokio::test]
    async fn persists_cookies_when_cookie_jar_enabled() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/login"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("set-cookie", "sid=abc999; Path=/"),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/me"))
            .and(header("cookie", "sid=abc999"))
            .respond_with(ResponseTemplate::new(200).set_body_string("authed"))
            .mount(&server)
            .await;

        let client = HttpClient::with_config(HttpClientConfig {
            cookie_jar: true,
            ..Default::default()
        });

        let login = RequestSpec {
            url: format!("{}/login", server.uri()),
            ..Default::default()
        };
        let me = RequestSpec {
            url: format!("{}/me", server.uri()),
            ..Default::default()
        };

        assert_eq!(
            client
                .execute(&login, 5000, CancellationToken::new())
                .await
                .response
                .unwrap()
                .status,
            200
        );
        let me_res = client.execute(&me, 5000, CancellationToken::new()).await;
        assert_eq!(me_res.response.unwrap().status, 200);
    }

    struct FlakyResponder(Arc<AtomicUsize>);
    impl Respond for FlakyResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            if n < 2 {
                ResponseTemplate::new(503)
            } else {
                ResponseTemplate::new(200).set_body_string("recovered")
            }
        }
    }

    #[tokio::test]
    async fn retries_explicitly_configured_status_codes() {
        let server = MockServer::start().await;
        let counter = Arc::new(AtomicUsize::new(0));
        Mock::given(method("GET"))
            .and(path("/flaky"))
            .respond_with(FlakyResponder(counter.clone()))
            .mount(&server)
            .await;

        let client = HttpClient::new();
        let req = RequestSpec {
            url: format!("{}/flaky", server.uri()),
            retry: Some(RetryPolicy {
                attempts: 3,
                backoff: RetryBackoff::Fixed,
                base_delay_ms: 10,
                retry_on: vec![503],
                retry_on_network_error: true,
            }),
            ..Default::default()
        };

        let res = client.execute(&req, 5000, CancellationToken::new()).await;
        assert_eq!(counter.load(Ordering::SeqCst), 3);
        assert_eq!(res.response.unwrap().status, 200);
    }

    #[tokio::test]
    async fn truncates_response_exceeding_max_bytes() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big"))
            .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(1024)))
            .mount(&server)
            .await;

        let client = HttpClient::with_config(HttpClientConfig {
            max_response_bytes: 128,
            ..Default::default()
        });
        let req = RequestSpec {
            method: HttpMethod::Get,
            url: format!("{}/big", server.uri()),
            ..Default::default()
        };

        let res = client.execute(&req, 5000, CancellationToken::new()).await;
        assert!(res.error.is_none());
        let resp = res.response.unwrap();
        assert!(resp.truncated);
        assert_eq!(resp.body.len(), 128);
    }

    #[tokio::test]
    async fn supports_cancellation() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/slow"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
            .mount(&server)
            .await;

        let client = HttpClient::new();
        let req = RequestSpec {
            method: HttpMethod::Get,
            url: format!("{}/slow", server.uri()),
            ..Default::default()
        };
        let token = CancellationToken::new();
        let cancel_clone = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            cancel_clone.cancel();
        });

        let res = client.execute(&req, 5000, token).await;
        assert_eq!(res.error.as_deref(), Some("request cancelled"));
    }
}
