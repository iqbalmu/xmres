use std::time::{Duration, Instant};

use chrono::Utc;
use reqwest::{Method, Version};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xmres_core::{
    ApiKeyLocation, AuthConfig, ExecutionResult, HttpMethod, RequestBody, RequestSpec, ResponseData,
};

#[derive(Debug, Clone)]
pub struct HttpClient {
    client: reqwest::Client,
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpClient {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .build()
            .expect("reqwest client initialization");
        Self { client }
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

        let method = to_reqwest_method(req.method);
        let mut builder = self
            .client
            .request(method, &req.url)
            .timeout(Duration::from_millis(timeout_ms));

        let mut query_pairs: Vec<(&str, &str)> = req
            .query
            .iter()
            .filter(|q| q.enabled && !q.key.is_empty())
            .map(|q| (q.key.as_str(), q.value.as_str()))
            .collect();

        if let AuthConfig::ApiKey {
            key,
            value,
            location: ApiKeyLocation::Query,
        } = &req.auth
        {
            query_pairs.push((key.as_str(), value.as_str()));
        }

        if !query_pairs.is_empty() {
            builder = builder.query(&query_pairs);
        }

        for h in req
            .headers
            .iter()
            .filter(|h| h.enabled && !h.key.is_empty())
        {
            builder = builder.header(&h.key, &h.value);
        }

        match &req.auth {
            AuthConfig::None => {}
            AuthConfig::Bearer { token } => {
                builder = builder.bearer_auth(token);
            }
            AuthConfig::Basic { username, password } => {
                builder = builder.basic_auth(username, Some(password));
            }
            AuthConfig::ApiKey {
                key,
                value,
                location: ApiKeyLocation::Header,
            } => {
                builder = builder.header(key, value);
            }
            AuthConfig::ApiKey {
                location: ApiKeyLocation::Query,
                ..
            } => {}
        }

        match &req.body {
            RequestBody::None => {}
            RequestBody::Json(json) => {
                if !req
                    .headers
                    .iter()
                    .any(|h| h.enabled && h.key.eq_ignore_ascii_case("content-type"))
                {
                    builder = builder.header("Content-Type", "application/json");
                }
                builder = builder.body(json.clone());
            }
            RequestBody::Raw {
                content,
                content_type,
            } => {
                if let Some(ct) = content_type {
                    builder = builder.header("Content-Type", ct);
                }
                builder = builder.body(content.clone());
            }
            RequestBody::FormUrlEncoded(items) => {
                let form: Vec<(&str, &str)> = items
                    .iter()
                    .filter(|i| i.enabled && !i.key.is_empty())
                    .map(|i| (i.key.as_str(), i.value.as_str()))
                    .collect();
                builder = builder.form(&form);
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
                return ExecutionResult {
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
                };
            }
            res = self.client.execute(built) => res,
        };

        let resp = match resp_res {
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

        let body_bytes = match resp.bytes().await {
            Ok(b) => b.to_vec(),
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
        };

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
                protocol,
                cookies,
            }),
            error: None,
            assertions: Vec::new(),
            duration_ms,
        }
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
    use xmres_core::KeyValue;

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
        assert!(resp.body_text().contains("true"));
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
