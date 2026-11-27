use crate::model::{ApiKeyLocation, AuthConfig, HttpMethod, MultipartField, RequestBody, RequestSpec};

/// Canonical normalized HTTP request shared by `curl` export and `http-client`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedRequest {
    pub method: HttpMethod,
    pub url: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub basic_auth: Option<(String, String)>,
    pub body: NormalizedBody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormalizedBody {
    None,
    Text(String),
    FormUrlEncoded(Vec<(String, String)>),
    Multipart(Vec<MultipartField>),
}

/// Expands a `RequestSpec` into canonical query pairs, headers, auth, and body
/// without duplicating precedence rules between transport and cURL rendering.
pub fn normalize_request(req: &RequestSpec) -> NormalizedRequest {
    let mut query: Vec<(String, String)> = req
        .query
        .iter()
        .filter(|q| q.enabled && !q.key.is_empty())
        .map(|q| (q.key.clone(), q.value.clone()))
        .collect();

    if let AuthConfig::ApiKey {
        key,
        value,
        location: ApiKeyLocation::Query,
    } = &req.auth
        && !key.trim().is_empty()
    {
        query.push((key.clone(), value.clone()));
    }

    let mut headers: Vec<(String, String)> = req
        .headers
        .iter()
        .filter(|h| h.enabled && !h.key.is_empty())
        .map(|h| (h.key.clone(), h.value.clone()))
        .collect();

    let mut basic_auth = None;
    match &req.auth {
        AuthConfig::None => {}
        AuthConfig::Bearer { token } => {
            if !token.is_empty()
                && !has_header(&headers, "authorization")
            {
                headers.push(("Authorization".to_string(), format!("Bearer {token}")));
            }
        }
        AuthConfig::Basic { username, password } => {
            if !username.is_empty() || !password.is_empty() {
                basic_auth = Some((username.clone(), password.clone()));
            }
        }
        AuthConfig::ApiKey {
            key,
            value,
            location: ApiKeyLocation::Header,
        } => {
            if !key.trim().is_empty() {
                headers.push((key.clone(), value.clone()));
            }
        }
        AuthConfig::ApiKey {
            location: ApiKeyLocation::Query,
            ..
        } => {}
        AuthConfig::OAuth2 {
            access_token: Some(token),
            ..
        } => {
            if !token.is_empty() && !has_header(&headers, "authorization") {
                headers.push(("Authorization".to_string(), format!("Bearer {token}")));
            }
        }
        AuthConfig::OAuth2 {
            access_token: None, ..
        } => {}
    }

    let body = match &req.body {
        RequestBody::None => NormalizedBody::None,
        RequestBody::Json(json) => {
            if !has_header(&headers, "content-type") {
                headers.push(("Content-Type".to_string(), "application/json".to_string()));
            }
            NormalizedBody::Text(json.clone())
        }
        RequestBody::Raw {
            content,
            content_type,
        } => {
            if let Some(ct) = content_type
                && !ct.trim().is_empty()
                && !has_header(&headers, "content-type")
            {
                headers.push(("Content-Type".to_string(), ct.clone()));
            }
            NormalizedBody::Text(content.clone())
        }
        RequestBody::FormUrlEncoded(items) => {
            let pairs = items
                .iter()
                .filter(|i| i.enabled && !i.key.is_empty())
                .map(|i| (i.key.clone(), i.value.clone()))
                .collect();
            NormalizedBody::FormUrlEncoded(pairs)
        }
        RequestBody::Multipart(fields) => {
            let active = fields
                .iter()
                .filter(|f| f.enabled && !f.name.is_empty())
                .cloned()
                .collect();
            NormalizedBody::Multipart(active)
        }
    };

    NormalizedRequest {
        method: req.method,
        url: req.url.clone(),
        query,
        headers,
        basic_auth,
        body,
    }
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
}
