use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::Utc;
use regex::Regex;
use uuid::Uuid;

use crate::error::{CoreError, Result};
use crate::model::{AuthConfig, KeyValue, MultipartField, RequestBody, RequestSpec};

static VAR_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\?\{\{\s*(\$?[a-zA-Z0-9_.-]+)\s*\}\}").expect("valid regex"));

const MAX_RECURSION_DEPTH: usize = 5;

#[derive(Debug, Clone, Default)]
pub struct VariableContext {
    vars: BTreeMap<String, String>,
}

impl VariableContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.vars.insert(key.into(), value.into());
    }

    pub fn extend(&mut self, iter: impl IntoIterator<Item = (String, String)>) {
        self.vars.extend(iter);
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars
            .get(key)
            .or_else(|| key.strip_prefix("env.").and_then(|k| self.vars.get(k)))
            .map(String::as_str)
    }

    fn resolve_dynamic(name: &str) -> Option<String> {
        match name {
            "$uuid" | "$guid" => Some(Uuid::new_v4().to_string()),
            "$timestamp" => Some(Utc::now().timestamp().to_string()),
            "$timestampMs" | "$timestamp_ms" => Some(Utc::now().timestamp_millis().to_string()),
            "$isoTimestamp" | "$iso_timestamp" => Some(Utc::now().to_rfc3339()),
            "$randomInt" | "$random_int" => {
                let bytes = *Uuid::new_v4().as_bytes();
                let n = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % 1_000_000;
                Some(n.to_string())
            }
            "$randomHex" | "$random_hex" => {
                let raw = Uuid::new_v4().simple().to_string();
                Some(raw[..16].to_string())
            }
            _ => None,
        }
    }

    /// Interpolates `{{var}}` and dynamic `{{$uuid}}` / `{{$timestamp}}` placeholders
    /// (with up to 5 levels of nested variable expansion).
    /// Prefix with a backslash (`\{{var}}`) to emit a literal `{{var}}`.
    pub fn interpolate(&self, input: &str) -> Result<String> {
        self.interpolate_depth(input, 0)
    }

    fn interpolate_depth(&self, input: &str, depth: usize) -> Result<String> {
        if depth > MAX_RECURSION_DEPTH {
            return Err(CoreError::VariableResolution(
                "variable interpolation exceeded max recursion depth (possible cycle)".into(),
            ));
        }

        let mut out = String::with_capacity(input.len());
        let mut last = 0;

        for caps in VAR_PATTERN.captures_iter(input) {
            let full = caps.get(0).expect("capture 0");
            out.push_str(&input[last..full.start()]);

            if full.as_str().starts_with('\\') {
                out.push_str(&full.as_str()[1..]);
            } else {
                let name = caps.get(1).expect("capture 1").as_str();
                if let Some(val) = self.get(name) {
                    if val.contains("{{") {
                        out.push_str(&self.interpolate_depth(val, depth + 1)?);
                    } else {
                        out.push_str(val);
                    }
                } else if let Some(dyn_val) = Self::resolve_dynamic(name) {
                    out.push_str(&dyn_val);
                } else {
                    return Err(CoreError::VariableResolution(format!(
                        "unresolved variable `{{{{{name}}}}}`"
                    )));
                }
            }
            last = full.end();
        }
        out.push_str(&input[last..]);
        Ok(out)
    }

    pub fn resolve_request(&self, req: &RequestSpec) -> Result<RequestSpec> {
        let mut resolved = req.clone();
        resolved.url = self.interpolate(&req.url)?;

        resolved.query = resolve_kv_list(&req.query, self)?;
        resolved.headers = resolve_kv_list(&req.headers, self)?;

        resolved.auth = match &req.auth {
            AuthConfig::None => AuthConfig::None,
            AuthConfig::Bearer { token } => AuthConfig::Bearer {
                token: self.interpolate(token)?,
            },
            AuthConfig::Basic { username, password } => AuthConfig::Basic {
                username: self.interpolate(username)?,
                password: self.interpolate(password)?,
            },
            AuthConfig::ApiKey {
                key,
                value,
                location,
            } => AuthConfig::ApiKey {
                key: self.interpolate(key)?,
                value: self.interpolate(value)?,
                location: *location,
            },
            AuthConfig::OAuth2 {
                grant_type,
                token_url,
                auth_url,
                client_id,
                client_secret,
                scope,
                refresh_token,
                access_token,
                use_pkce,
            } => AuthConfig::OAuth2 {
                grant_type: *grant_type,
                token_url: self.interpolate(token_url)?,
                auth_url: auth_url
                    .as_deref()
                    .map(|s| self.interpolate(s))
                    .transpose()?,
                client_id: self.interpolate(client_id)?,
                client_secret: self.interpolate(client_secret)?,
                scope: scope
                    .as_deref()
                    .map(|s| self.interpolate(s))
                    .transpose()?,
                refresh_token: refresh_token
                    .as_deref()
                    .map(|s| self.interpolate(s))
                    .transpose()?,
                access_token: access_token
                    .as_deref()
                    .map(|s| self.interpolate(s))
                    .transpose()?,
                use_pkce: *use_pkce,
            },
        };

        resolved.body = match &req.body {
            RequestBody::None => RequestBody::None,
            RequestBody::Json(s) => RequestBody::Json(self.interpolate(s)?),
            RequestBody::Raw {
                content,
                content_type,
            } => RequestBody::Raw {
                content: self.interpolate(content)?,
                content_type: content_type
                    .as_ref()
                    .map(|ct| self.interpolate(ct))
                    .transpose()?,
            },
            RequestBody::FormUrlEncoded(items) => {
                RequestBody::FormUrlEncoded(resolve_kv_list(items, self)?)
            }
            RequestBody::Multipart(fields) => {
                RequestBody::Multipart(resolve_multipart_list(fields, self)?)
            }
        };

        resolved.tests = req
            .tests
            .iter()
            .map(|expr| self.interpolate(expr))
            .collect::<Result<Vec<_>>>()?;

        Ok(resolved)
    }
}

fn resolve_kv_list(items: &[KeyValue], ctx: &VariableContext) -> Result<Vec<KeyValue>> {
    items
        .iter()
        .map(|kv| {
            if !kv.enabled {
                return Ok(kv.clone());
            }
            Ok(KeyValue {
                key: ctx.interpolate(&kv.key)?,
                value: ctx.interpolate(&kv.value)?,
                enabled: true,
            })
        })
        .collect()
}

fn resolve_multipart_list(
    fields: &[MultipartField],
    ctx: &VariableContext,
) -> Result<Vec<MultipartField>> {
    fields
        .iter()
        .map(|f| {
            if !f.enabled {
                return Ok(f.clone());
            }
            Ok(MultipartField {
                name: ctx.interpolate(&f.name)?,
                value: ctx.interpolate(&f.value)?,
                is_file: f.is_file,
                content_type: f
                    .content_type
                    .as_ref()
                    .map(|ct| ctx.interpolate(ct))
                    .transpose()?,
                enabled: true,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_variables_nested_and_dynamic_helpers() {
        let mut ctx = VariableContext::new();
        ctx.insert("host", "https://api.example.com");
        ctx.insert("base_url", "{{host}}/v1");
        ctx.insert("token", "abc123");

        let out = ctx
            .interpolate("{{base_url}}/users?t={{env.token}}&req={{$uuid}}&ts={{$timestamp}}&n={{$randomInt}}")
            .unwrap();
        assert!(out.starts_with("https://api.example.com/v1/users?t=abc123&req="));
        assert!(!out.contains("{{"));
    }

    #[test]
    fn detects_variable_cycles() {
        let mut ctx = VariableContext::new();
        ctx.insert("a", "{{b}}");
        ctx.insert("b", "{{a}}");
        assert!(matches!(
            ctx.interpolate("{{a}}"),
            Err(CoreError::VariableResolution(_))
        ));
    }

    #[test]
    fn supports_escaped_literal_braces() {
        let mut ctx = VariableContext::new();
        ctx.insert("name", "ada");

        let out = ctx
            .interpolate(r#"hello {{name}}, literal \{{not_a_var}}"#)
            .unwrap();
        assert_eq!(out, "hello ada, literal {{not_a_var}}");
    }

    #[test]
    fn fails_on_missing_variable() {
        let ctx = VariableContext::new();
        let err = ctx.interpolate("{{missing}}/path").unwrap_err();
        assert!(matches!(err, CoreError::VariableResolution(_)));
    }

    #[test]
    fn resolves_full_request_including_multipart_and_tests() {
        let mut ctx = VariableContext::new();
        ctx.insert("host", "http://localhost:8080");
        ctx.insert("api_key", "secret-key");
        ctx.insert("expected_id", "42");

        let req = RequestSpec {
            url: "{{host}}/items".into(),
            headers: vec![KeyValue::new("X-Custom", "{{api_key}}")],
            auth: AuthConfig::Bearer {
                token: "{{api_key}}".into(),
            },
            body: RequestBody::Multipart(vec![MultipartField::text("token", "{{api_key}}")]),
            tests: vec!["body.id == {{expected_id}}".into()],
            ..Default::default()
        };

        let resolved = ctx.resolve_request(&req).unwrap();
        assert_eq!(resolved.url, "http://localhost:8080/items");
        assert_eq!(resolved.headers[0].value, "secret-key");
        assert_eq!(
            resolved.body,
            RequestBody::Multipart(vec![MultipartField::text("token", "secret-key")])
        );
        assert_eq!(resolved.tests, vec!["body.id == 42".to_string()]);
    }
}
