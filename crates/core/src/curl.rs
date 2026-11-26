use crate::model::{ApiKeyLocation, AuthConfig, RequestSpec};
use crate::request::{NormalizedBody, normalize_request};

const SENSITIVE_HEADERS: [&str; 5] = [
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "cookie",
    "set-cookie",
];

fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    let escaped = s.replace('\'', "'\"'\"'");
    format!("'{escaped}'")
}

/// Renders a `RequestSpec` as a reproducible `curl` command (unmasked).
pub fn to_curl(req: &RequestSpec) -> String {
    render_curl(req, false, |s| s.to_string())
}

/// Renders a `RequestSpec` as a `curl` command with auth credentials, sensitive headers,
/// and any secret values matched by `mask_fn` redacted to `***`.
pub fn to_curl_redacted<F>(req: &RequestSpec, mask_fn: F) -> String
where
    F: Fn(&str) -> String,
{
    render_curl(req, true, mask_fn)
}

fn render_curl<F>(req: &RequestSpec, redact_auth: bool, mask_fn: F) -> String
where
    F: Fn(&str) -> String,
{
    let mut normalized = normalize_request(req);
    let mut parts = vec![format!("curl -X {}", normalized.method.as_str())];

    if redact_auth {
        if let AuthConfig::ApiKey {
            key,
            location: ApiKeyLocation::Query,
            ..
        } = &req.auth
        {
            for (k, v) in &mut normalized.query {
                if k == key {
                    *v = "***".to_string();
                }
            }
        }
        if let AuthConfig::ApiKey {
            key,
            location: ApiKeyLocation::Header,
            ..
        } = &req.auth
        {
            for (k, v) in &mut normalized.headers {
                if k.eq_ignore_ascii_case(key) {
                    *v = "***".to_string();
                }
            }
        }
    }

    let mut url = if redact_auth {
        mask_fn(&normalized.url)
    } else {
        normalized.url
    };

    if !normalized.query.is_empty() {
        let query_pairs: Vec<(String, String)> = normalized
            .query
            .into_iter()
            .map(|(k, v)| {
                if redact_auth {
                    (mask_fn(&k), mask_fn(&v))
                } else {
                    (k, v)
                }
            })
            .collect();
        let qs = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(query_pairs)
            .finish();
        let sep = if url.contains('?') { '&' } else { '?' };
        url.push(sep);
        url.push_str(&qs);
    }

    parts.push(shell_quote(&url));

    for (k, v) in normalized.headers {
        let value = if redact_auth
            && SENSITIVE_HEADERS
                .iter()
                .any(|h| k.eq_ignore_ascii_case(h))
        {
            if k.eq_ignore_ascii_case("authorization") && v.to_ascii_lowercase().starts_with("bearer ")
            {
                "Bearer ***".to_string()
            } else {
                "***".to_string()
            }
        } else if redact_auth {
            mask_fn(&v)
        } else {
            v
        };
        parts.push(format!("-H {}", shell_quote(&format!("{k}: {value}"))));
    }

    if let Some((username, password)) = normalized.basic_auth {
        let cred = if redact_auth {
            format!("{}:{}", mask_fn(&username), "***")
        } else {
            format!("{username}:{password}")
        };
        parts.push(format!("-u {}", shell_quote(&cred)));
    }

    match normalized.body {
        NormalizedBody::None => {}
        NormalizedBody::Text(body) => {
            let rendered = if redact_auth { mask_fn(&body) } else { body };
            parts.push(format!("-d {}", shell_quote(&rendered)));
        }
        NormalizedBody::FormUrlEncoded(items) => {
            for (k, v) in items {
                let pair = if redact_auth {
                    format!("{}={}", mask_fn(&k), mask_fn(&v))
                } else {
                    format!("{k}={v}")
                };
                parts.push(format!("--data-urlencode {}", shell_quote(&pair)));
            }
        }
        NormalizedBody::Multipart(fields) => {
            for f in fields {
                let val = if f.is_file {
                    format!("@{}", f.value)
                } else if redact_auth {
                    mask_fn(&f.value)
                } else {
                    f.value
                };
                let mut expr = format!("{}={val}", if redact_auth { mask_fn(&f.name) } else { f.name });
                if let Some(ct) = f.content_type
                    && !ct.trim().is_empty()
                {
                    expr.push_str(&format!(";type={ct}"));
                }
                parts.push(format!("-F {}", shell_quote(&expr)));
            }
        }
    }

    parts.join(" \\\n  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HttpMethod, KeyValue, RequestBody};

    #[test]
    fn generates_curl_with_query_and_bearer() {
        let req = RequestSpec {
            method: HttpMethod::Post,
            url: "https://api.example.com/users".into(),
            query: vec![KeyValue::new("page", "1")],
            auth: AuthConfig::Bearer {
                token: "tok".into(),
            },
            body: RequestBody::Json(r#"{"name":"ada"}"#.into()),
            ..Default::default()
        };
        let cmd = to_curl(&req);
        assert!(cmd.contains("curl -X POST"));
        assert!(cmd.contains("'https://api.example.com/users?page=1'"));
        assert!(cmd.contains("'Authorization: Bearer tok'"));
        assert!(cmd.contains("'Content-Type: application/json'"));
    }

    #[test]
    fn redacts_secrets_and_auth_in_redacted_curl() {
        let req = RequestSpec {
            method: HttpMethod::Post,
            url: "https://api.example.com/users?secret=s3cr3t".into(),
            headers: vec![KeyValue::new("X-Custom", "val-s3cr3t")],
            auth: AuthConfig::Bearer {
                token: "raw-bearer-token".into(),
            },
            body: RequestBody::Json(r#"{"tok":"s3cr3t"}"#.into()),
            ..Default::default()
        };
        let cmd = to_curl_redacted(&req, |s| s.replace("s3cr3t", "***"));
        assert!(!cmd.contains("raw-bearer-token"));
        assert!(!cmd.contains("s3cr3t"));
        assert!(cmd.contains("'Authorization: Bearer ***'"));
        assert!(cmd.contains("val-***"));
    }

    #[test]
    fn does_not_duplicate_raw_content_type_header() {
        let req = RequestSpec {
            method: HttpMethod::Post,
            url: "https://api.example.com/raw".into(),
            headers: vec![KeyValue::new("Content-Type", "text/xml")],
            body: RequestBody::Raw {
                content: "<ok/>".into(),
                content_type: Some("text/plain".into()),
            },
            ..Default::default()
        };
        let cmd = to_curl(&req);
        assert_eq!(cmd.matches("Content-Type:").count(), 1);
        assert!(cmd.contains("text/xml"));
    }
}
