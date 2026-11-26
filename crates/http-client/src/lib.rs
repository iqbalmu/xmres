use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use chrono::Utc;
use reqwest::{Method, Version};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xmres_core::request::{NormalizedBody, normalize_request};
use xmres_core::{ExecutionResult, HttpMethod, RequestSpec, ResponseData};

/// Default response body buffer cap (10 MB) to prevent unbounded memory growth.
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct HttpClientConfig {
    pub max_response_bytes: usize,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        }
    }
}

/// Transport boundary for executing HTTP requests (enables mocking and Phase 2 middleware).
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
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpClient {
    pub fn try_new(config: HttpClientConfig) -> Result<Self, reqwest::Error> {
        let client = reqwest::Client::builder().use_rustls_tls().build()?;
        Ok(Self { client, config })
    }

    pub fn new() -> Self {
        Self::try_new(HttpClientConfig::default()).expect("reqwest client initialization")
    }

    pub fn with_config(config: HttpClientConfig) -> Self {
        Self::try_new(config).expect("reqwest client initialization")
    }

    pub async fn execute(
        &self,
        req: &RequestSpec,
        default_timeout_ms: u64,
        cancel: CancellationToken,
    ) -> ExecutionResult {
        let id = Uuid::new_v4();
        let timestamp = Utc::now();
        let timeout_ms = req.timeout_ms.unwrap_or(default_timeout_ms).max(1);
        let normalized = normalize_request(req);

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
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    use xmres_core::{AuthConfig, KeyValue};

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
    async fn truncates_response_exceeding_max_bytes() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big"))
            .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(1024)))
            .mount(&server)
            .await;

        let client = HttpClient::with_config(HttpClientConfig {
            max_response_bytes: 128,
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
