use crate::model::{ApiKeyLocation, AuthConfig, RequestBody, RequestSpec};

fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    let escaped = s.replace('\'', "'\"'\"'");
    format!("'{escaped}'")
}

/// Renders a `RequestSpec` as a reproducible `curl` command.
pub fn to_curl(req: &RequestSpec) -> String {
    let mut parts = vec![format!("curl -X {}", req.method.as_str())];

    let mut url = req.url.clone();
    let mut query_pairs: Vec<(String, String)> = req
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
    {
        query_pairs.push((key.clone(), value.clone()));
    }

    if !query_pairs.is_empty() {
        let qs = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(query_pairs)
            .finish();
        let sep = if url.contains('?') { '&' } else { '?' };
        url.push(sep);
        url.push_str(&qs);
    }

    parts.push(shell_quote(&url));

    for h in req
        .headers
        .iter()
        .filter(|h| h.enabled && !h.key.is_empty())
    {
        parts.push(format!(
            "-H {}",
            shell_quote(&format!("{}: {}", h.key, h.value))
        ));
    }

    match &req.auth {
        AuthConfig::None => {}
        AuthConfig::Bearer { token } => {
            parts.push(format!(
                "-H {}",
                shell_quote(&format!("Authorization: Bearer {token}"))
            ));
        }
        AuthConfig::Basic { username, password } => {
            parts.push(format!(
                "-u {}",
                shell_quote(&format!("{username}:{password}"))
            ));
        }
        AuthConfig::ApiKey {
            key,
            value,
            location: ApiKeyLocation::Header,
        } => {
            parts.push(format!("-H {}", shell_quote(&format!("{key}: {value}"))));
        }
        AuthConfig::ApiKey {
            location: ApiKeyLocation::Query,
            ..
        } => {}
    }

    match &req.body {
        RequestBody::None => {}
        RequestBody::Json(body) => {
            if !req
                .headers
                .iter()
                .any(|h| h.enabled && h.key.eq_ignore_ascii_case("content-type"))
            {
                parts.push(format!(
                    "-H {}",
                    shell_quote("Content-Type: application/json")
                ));
            }
            parts.push(format!("-d {}", shell_quote(body)));
        }
        RequestBody::Raw {
            content,
            content_type,
        } => {
            if let Some(ct) = content_type {
                parts.push(format!(
                    "-H {}",
                    shell_quote(&format!("Content-Type: {ct}"))
                ));
            }
            parts.push(format!("-d {}", shell_quote(content)));
        }
        RequestBody::FormUrlEncoded(items) => {
            for item in items.iter().filter(|i| i.enabled && !i.key.is_empty()) {
                parts.push(format!(
                    "--data-urlencode {}",
                    shell_quote(&format!("{}={}", item.key, item.value))
                ));
            }
        }
    }

    parts.join(" \\\n  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HttpMethod, KeyValue};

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
}
