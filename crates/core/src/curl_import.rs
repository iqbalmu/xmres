use std::str::FromStr;

use url::Url;

use crate::error::{CoreError, Result};
use crate::model::{AuthConfig, HttpMethod, KeyValue, MultipartField, RequestBody, RequestSpec};

/// Parses a `curl` command string into an `xmres` `RequestSpec`.
///
/// Supports shell quoting (`'...'`, `"..."`, `$'...'`), line continuations (`\\\n`),
/// `-X/--request`, `-H/--header`, `-u/--user`, `-A/--user-agent`, `-b/--cookie`,
/// `-d/--data/--data-raw/--data-binary/--data-ascii`, `--data-urlencode`,
/// `-F/--form` (including `@file` and `;type=...`), `-G/--get`, and `-m/--max-time`.
pub fn import_curl(raw: &str) -> Result<RequestSpec> {
    let tokens = tokenize_shell(raw)?;
    if tokens.is_empty() {
        return Err(CoreError::Validation("empty cURL command".into()));
    }

    let mut idx = 0usize;
    if tokens[0] == "curl" {
        idx = 1;
    }

    let mut method: Option<HttpMethod> = None;
    let mut force_get = false;
    let mut raw_url: Option<String> = None;
    let mut headers: Vec<KeyValue> = Vec::new();
    let mut auth = AuthConfig::None;
    let mut raw_data: Vec<String> = Vec::new();
    let mut form_urlencode: Vec<KeyValue> = Vec::new();
    let mut multipart: Vec<MultipartField> = Vec::new();
    let mut timeout_ms: Option<u64> = None;

    while idx < tokens.len() {
        let tok = tokens[idx].as_str();
        match tok {
            "-X" | "--request" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                method = Some(HttpMethod::from_str(&val)?);
            }
            "-H" | "--header" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                if let Some((k, v)) = val.split_once(':') {
                    let key = k.trim();
                    let value = v.trim();
                    if key.eq_ignore_ascii_case("authorization")
                        && let Some(bearer) = value
                            .strip_prefix("Bearer ")
                            .or_else(|| value.strip_prefix("bearer "))
                    {
                        auth = AuthConfig::Bearer {
                            token: bearer.trim().to_string(),
                        };
                    } else if !key.is_empty() {
                        headers.push(KeyValue::new(key, value));
                    }
                }
            }
            "-u" | "--user" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                let (user, pass) = val.split_once(':').unwrap_or((val.as_str(), ""));
                auth = AuthConfig::Basic {
                    username: user.to_string(),
                    password: pass.to_string(),
                };
            }
            "-A" | "--user-agent" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                headers.push(KeyValue::new("User-Agent", val));
            }
            "-b" | "--cookie" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                headers.push(KeyValue::new("Cookie", val));
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                raw_data.push(val);
            }
            "--data-urlencode" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                let (k, v) = val.split_once('=').unwrap_or((val.as_str(), ""));
                form_urlencode.push(KeyValue::new(k, v));
            }
            "-F" | "--form" | "--form-string" => {
                let is_string_only = tok == "--form-string";
                let val = next_arg(&tokens, &mut idx, tok)?;
                if let Some((name, rhs)) = val.split_once('=') {
                    let (value_part, content_type) = split_form_type(rhs);
                    let (is_file, clean_val) =
                        if !is_string_only && let Some(path) = value_part.strip_prefix('@') {
                            (true, path.to_string())
                        } else {
                            (false, value_part.to_string())
                        };
                    multipart.push(MultipartField {
                        name: name.to_string(),
                        value: clean_val,
                        is_file,
                        content_type,
                        enabled: true,
                    });
                }
            }
            "-G" | "--get" => {
                force_get = true;
            }
            "-I" | "--head" => {
                method = Some(HttpMethod::Head);
            }
            "-m" | "--max-time" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                if let Ok(secs) = val.parse::<f64>()
                    && secs > 0.0
                {
                    timeout_ms = Some((secs * 1000.0) as u64);
                }
            }
            "--url" => {
                let val = next_arg(&tokens, &mut idx, tok)?;
                raw_url = Some(val);
            }
            // Common flags without values we safely ignore during import.
            "-s" | "--silent" | "-S" | "--show-error" | "-L" | "--location" | "-k"
            | "--insecure" | "-v" | "--verbose" | "-i" | "--include" | "--compressed" => {}
            // Common flags taking one argument we safely skip.
            "-o" | "--output" | "-x" | "--proxy" | "--connect-timeout" | "--cacert" => {
                let _ = next_arg(&tokens, &mut idx, tok)?;
            }
            s if s.starts_with("--request=") => {
                method = Some(HttpMethod::from_str(&s["--request=".len()..])?);
            }
            s if s.starts_with("--url=") => {
                raw_url = Some(s["--url=".len()..].to_string());
            }
            s if s.starts_with('-') => {
                // Unknown short/long flag; ignore safely.
            }
            positional => {
                if raw_url.is_none() {
                    raw_url = Some(positional.to_string());
                }
            }
        }
        idx += 1;
    }

    let raw_url = raw_url.ok_or_else(|| {
        CoreError::Validation("cURL command does not contain a target URL".into())
    })?;

    // Extract query parameters cleanly when URL parses as a valid HTTP(S) URL.
    let (clean_url, mut query) = split_url_query(&raw_url);

    let has_body_data = !raw_data.is_empty() || !form_urlencode.is_empty() || !multipart.is_empty();
    let final_method = if force_get {
        HttpMethod::Get
    } else if let Some(m) = method {
        m
    } else if has_body_data {
        HttpMethod::Post
    } else {
        HttpMethod::Get
    };

    let content_type = headers
        .iter()
        .find(|h| h.key.eq_ignore_ascii_case("content-type"))
        .map(|h| h.value.to_ascii_lowercase());

    let body = if force_get {
        for item in form_urlencode {
            query.push(item);
        }
        for d in raw_data {
            for (k, v) in url::form_urlencoded::parse(d.as_bytes()) {
                query.push(KeyValue::new(k.into_owned(), v.into_owned()));
            }
        }
        RequestBody::None
    } else if !multipart.is_empty() {
        RequestBody::Multipart(multipart)
    } else if !form_urlencode.is_empty() {
        RequestBody::FormUrlEncoded(form_urlencode)
    } else if !raw_data.is_empty() {
        let joined = raw_data.join("&");
        let is_json_ct = content_type
            .as_deref()
            .is_some_and(|ct| ct.contains("json"));
        let is_form_ct = content_type
            .as_deref()
            .is_some_and(|ct| ct.contains("x-www-form-urlencoded"));

        if is_json_ct || serde_json::from_str::<serde_json::Value>(&joined).is_ok() {
            RequestBody::Json(joined)
        } else if is_form_ct {
            let pairs = url::form_urlencoded::parse(joined.as_bytes())
                .map(|(k, v)| KeyValue::new(k.into_owned(), v.into_owned()))
                .collect();
            RequestBody::FormUrlEncoded(pairs)
        } else {
            RequestBody::Raw {
                content: joined,
                content_type,
            }
        }
    } else {
        RequestBody::None
    };

    let slug_path = Url::parse(&clean_url)
        .ok()
        .map(|u| u.path().to_string())
        .unwrap_or_else(|| "/".to_string());
    let slug = slug_path
        .trim_matches('/')
        .replace('/', ".")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>();
    let id = if slug.is_empty() {
        format!("{}.root", final_method.as_str().to_lowercase())
    } else {
        format!("{}.{}", final_method.as_str().to_lowercase(), slug)
    };
    let name = format!("{} {}", final_method.as_str(), slug_path);

    Ok(RequestSpec {
        id,
        name,
        method: final_method,
        url: clean_url,
        query,
        headers,
        auth,
        body,
        timeout_ms,
        retry: None,
        extract: Default::default(),
        tests: Vec::new(),
    })
}

fn next_arg(tokens: &[String], idx: &mut usize, flag: &str) -> Result<String> {
    *idx += 1;
    tokens
        .get(*idx)
        .cloned()
        .ok_or_else(|| CoreError::Validation(format!("missing value for cURL flag `{flag}`")))
}

fn split_form_type(rhs: &str) -> (&str, Option<String>) {
    if let Some((val, rest)) = rhs.split_once(";type=") {
        let ct = rest.split(';').next().unwrap_or("").trim();
        (
            val,
            if ct.is_empty() {
                None
            } else {
                Some(ct.to_string())
            },
        )
    } else {
        (rhs, None)
    }
}

fn split_url_query(raw: &str) -> (String, Vec<KeyValue>) {
    let Ok(mut parsed) = Url::parse(raw) else {
        return (raw.to_string(), Vec::new());
    };
    let query: Vec<KeyValue> = parsed
        .query_pairs()
        .map(|(k, v)| KeyValue::new(k.into_owned(), v.into_owned()))
        .collect();
    if !query.is_empty() {
        parsed.set_query(None);
    }
    (parsed.to_string(), query)
}

fn tokenize_shell(input: &str) -> Result<Vec<String>> {
    let normalized = input.replace("\\\r\n", " ").replace("\\\n", " ");
    let chars: Vec<char> = normalized.chars().collect();
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut cur));
                in_token = false;
            }
            i += 1;
            continue;
        }

        in_token = true;
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                cur.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(CoreError::Validation("unterminated single quote in cURL".into()));
            }
            i += 1;
        } else if c == '$' && i + 1 < chars.len() && chars[i + 1] == '\'' {
            i += 2;
            while i < chars.len() && chars[i] != '\'' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    match chars[i] {
                        'n' => cur.push('\n'),
                        'r' => cur.push('\r'),
                        't' => cur.push('\t'),
                        '\\' => cur.push('\\'),
                        '\'' => cur.push('\''),
                        other => cur.push(other),
                    }
                } else {
                    cur.push(chars[i]);
                }
                i += 1;
            }
            if i >= chars.len() {
                return Err(CoreError::Validation(
                    "unterminated $'...' string in cURL".into(),
                ));
            }
            i += 1;
        } else if c == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    let next = chars[i + 1];
                    if matches!(next, '"' | '\\' | '$' | '`') {
                        cur.push(next);
                        i += 2;
                        continue;
                    }
                }
                cur.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(CoreError::Validation(
                    "unterminated double quote in cURL".into(),
                ));
            }
            i += 1;
        } else if c == '\\' && i + 1 < chars.len() {
            cur.push(chars[i + 1]);
            i += 2;
        } else {
            cur.push(c);
            i += 1;
        }
    }

    if in_token {
        tokens.push(cur);
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_complex_curl_with_headers_bearer_query_and_json() {
        let cmd = r#"curl -X POST 'https://api.example.com/v1/users?active=true&role=admin' \
          -H 'Authorization: Bearer tok_123' \
          -H 'Content-Type: application/json' \
          -H 'X-Trace: abc' \
          -d '{"name":"Ada","age":36}'"#;

        let req = import_curl(cmd).unwrap();
        assert_eq!(req.method, HttpMethod::Post);
        assert_eq!(req.url, "https://api.example.com/v1/users");
        assert_eq!(req.query.len(), 2);
        assert_eq!(req.query[0].key, "active");
        assert_eq!(req.query[0].value, "true");
        assert_eq!(
            req.auth,
            AuthConfig::Bearer {
                token: "tok_123".into()
            }
        );
        assert_eq!(
            req.body,
            RequestBody::Json(r#"{"name":"Ada","age":36}"#.into())
        );
    }

    #[test]
    fn imports_multipart_and_basic_auth_curl() {
        let cmd = r#"curl -u alice:secret -F 'title=Report' -F 'file=@./report.pdf;type=application/pdf' https://upload.example.com/files"#;
        let req = import_curl(cmd).unwrap();
        assert_eq!(req.method, HttpMethod::Post);
        assert_eq!(
            req.auth,
            AuthConfig::Basic {
                username: "alice".into(),
                password: "secret".into()
            }
        );
        let RequestBody::Multipart(fields) = req.body else {
            panic!("expected multipart body");
        };
        assert_eq!(fields.len(), 2);
        assert!(!fields[0].is_file);
        assert_eq!(fields[0].name, "title");
        assert!(fields[1].is_file);
        assert_eq!(fields[1].value, "./report.pdf");
        assert_eq!(fields[1].content_type.as_deref(), Some("application/pdf"));
    }
}
