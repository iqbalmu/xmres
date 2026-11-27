use std::collections::BTreeMap;

use serde_json::Value;

use crate::model::ResponseData;

/// Extracts a single string value from a `ResponseData` using a selector expression.
///
/// Supported selectors:
/// - JSONPath-like: `$.token`, `$.data.user.id`, `$.items[0].name`, `$.items.length`
/// - Body path: `body.token`, `body.items[0].id`, `body`
/// - Headers: `headers.x-request-id`, `header.etag`
/// - Cookies: `cookie.session_id` / `cookies.session_id`
/// - Status / timing: `status`, `response.time`, `response.ttfb`
pub fn extract_value(expr: &str, resp: &ResponseData) -> Option<String> {
    let parsed_json = serde_json::from_slice::<Value>(&resp.body).ok();
    extract_value_with_json(expr, resp, parsed_json.as_ref())
}

/// Evaluates all `name -> selector` extractors against `resp`, returning extracted values.
pub fn extract_all(
    extractors: &BTreeMap<String, String>,
    resp: &ResponseData,
) -> BTreeMap<String, String> {
    if extractors.is_empty() {
        return BTreeMap::new();
    }
    let parsed_json = serde_json::from_slice::<Value>(&resp.body).ok();
    let mut out = BTreeMap::new();
    for (var_name, expr) in extractors {
        if let Some(val) = extract_value_with_json(expr, resp, parsed_json.as_ref()) {
            out.insert(var_name.clone(), val);
        }
    }
    out
}

fn extract_value_with_json(
    expr: &str,
    resp: &ResponseData,
    parsed_json: Option<&Value>,
) -> Option<String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed == "status" {
        return Some(resp.status.to_string());
    }
    if trimmed == "response.time" || trimmed == "duration" {
        return Some(resp.duration_ms.to_string());
    }
    if trimmed == "response.ttfb" || trimmed == "ttfb" {
        return resp.ttfb_ms.map(|t| t.to_string());
    }
    if trimmed == "body" || trimmed == "$" {
        return Some(resp.body_text().into_owned());
    }

    if let Some(hdr) = trimmed
        .strip_prefix("headers.")
        .or_else(|| trimmed.strip_prefix("header."))
    {
        let vals = resp.headers_all(hdr.trim());
        if vals.is_empty() {
            return None;
        }
        return Some(vals.join(", "));
    }

    if let Some(cookie_name) = trimmed
        .strip_prefix("cookie.")
        .or_else(|| trimmed.strip_prefix("cookies."))
    {
        let want = cookie_name.trim();
        for raw in &resp.cookies {
            if let Some(first_pair) = raw.split(';').next()
                && let Some((k, v)) = first_pair.split_once('=')
                && k.trim() == want
            {
                return Some(v.trim().to_string());
            }
        }
        return None;
    }

    let json_path = trimmed
        .strip_prefix("$.")
        .or_else(|| trimmed.strip_prefix('$'))
        .or_else(|| trimmed.strip_prefix("body."))
        .or_else(|| trimmed.strip_prefix("body"))
        .unwrap_or(trimmed);

    let root = parsed_json?;
    let val = navigate_json_path(root, json_path)?;
    match val {
        ExtractedJson::Length(n) => Some(n.to_string()),
        ExtractedJson::Ref(Value::Null) => None,
        ExtractedJson::Ref(Value::String(s)) => Some(s.clone()),
        ExtractedJson::Ref(other) => Some(other.to_string()),
    }
}

enum ExtractedJson<'a> {
    Ref(&'a Value),
    Length(usize),
}

fn navigate_json_path<'a>(root: &'a Value, path: &str) -> Option<ExtractedJson<'a>> {
    let chars: Vec<char> = path.chars().collect();
    let mut cur = root;
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '.' {
            i += 1;
            continue;
        }
        if chars[i] == '[' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != ']' {
                i += 1;
            }
            if i >= chars.len() {
                return None;
            }
            let raw: String = chars[start..i].iter().collect();
            let raw = raw.trim();
            i += 1;

            if let Ok(idx) = raw.parse::<usize>() {
                cur = cur.as_array()?.get(idx)?;
            } else {
                let key = raw.trim_matches(|c| c == '"' || c == '\'');
                cur = cur.as_object()?.get(key)?;
            }
        } else {
            let start = i;
            while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            if token.is_empty() {
                continue;
            }
            let at_end = i >= chars.len();
            if token == "length" && at_end {
                match cur {
                    Value::Array(arr) => return Some(ExtractedJson::Length(arr.len())),
                    Value::String(s) => return Some(ExtractedJson::Length(s.chars().count())),
                    Value::Object(map) => {
                        if let Some(v) = map.get("length") {
                            return Some(ExtractedJson::Ref(v));
                        }
                        return Some(ExtractedJson::Length(map.len()));
                    }
                    _ => return None,
                }
            }
            if let Some(obj) = cur.as_object() {
                cur = obj.get(&token)?;
            } else {
                let arr = cur.as_array()?;
                let idx: usize = token.parse().ok()?;
                cur = arr.get(idx)?;
            }
        }
    }

    Some(ExtractedJson::Ref(cur))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_resp() -> ResponseData {
        ResponseData {
            status: 201,
            status_text: "Created".into(),
            headers: vec![("x-request-id".into(), "req-999".into())],
            body: br#"{"token":"jwt-abc","user":{"id":42,"roles":["admin","editor"]}}"#.to_vec(),
            size_bytes: 66,
            duration_ms: 88,
            ttfb_ms: Some(20),
            timing: None,
            truncated: false,
            protocol: "HTTP/1.1".into(),
            cookies: vec!["sid=cookie-val-1; HttpOnly; Path=/".into()],
        }
    }

    #[test]
    fn extracts_jsonpath_headers_cookies_and_status() {
        let resp = sample_resp();
        assert_eq!(extract_value("$.token", &resp).as_deref(), Some("jwt-abc"));
        assert_eq!(extract_value("$.user.id", &resp).as_deref(), Some("42"));
        assert_eq!(
            extract_value("$.user.roles[0]", &resp).as_deref(),
            Some("admin")
        );
        assert_eq!(
            extract_value("$.user.roles.length", &resp).as_deref(),
            Some("2")
        );
        assert_eq!(
            extract_value("headers.x-request-id", &resp).as_deref(),
            Some("req-999")
        );
        assert_eq!(
            extract_value("cookie.sid", &resp).as_deref(),
            Some("cookie-val-1")
        );
        assert_eq!(extract_value("status", &resp).as_deref(), Some("201"));
    }
}
