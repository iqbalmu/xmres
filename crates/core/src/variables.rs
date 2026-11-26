use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::error::{CoreError, Result};
use crate::model::{AuthConfig, KeyValue, RequestBody, RequestSpec};

static VAR_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\?\{\{\s*([a-zA-Z0-9_.-]+)\s*\}\}").expect("valid regex"));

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

    /// Interpolates `{{var}}` placeholders. Prefix with a backslash (`\{{var}}`)
    /// to emit a literal `{{var}}` without variable resolution.
    pub fn interpolate(&self, input: &str) -> Result<String> {
        let mut out = String::with_capacity(input.len());
        let mut last = 0;

        for caps in VAR_PATTERN.captures_iter(input) {
            let full = caps.get(0).expect("capture 0");
            out.push_str(&input[last..full.start()]);

            if full.as_str().starts_with('\\') {
                out.push_str(&full.as_str()[1..]);
            } else {
                let name = caps.get(1).expect("capture 1").as_str();
                let val = self.get(name).ok_or_else(|| {
                    CoreError::VariableResolution(format!("unresolved variable `{{{{{name}}}}}`"))
                })?;
                out.push_str(val);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_variables_and_env_prefix() {
        let mut ctx = VariableContext::new();
        ctx.insert("base_url", "https://api.example.com");
        ctx.insert("token", "abc123");

        let out = ctx
            .interpolate("{{base_url}}/users?t={{env.token}}")
            .unwrap();
        assert_eq!(out, "https://api.example.com/users?t=abc123");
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
    fn resolves_full_request_including_tests() {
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
            body: RequestBody::Json(r#"{"key":"{{api_key}}"}"#.into()),
            tests: vec!["body.id == {{expected_id}}".into()],
            ..Default::default()
        };

        let resolved = ctx.resolve_request(&req).unwrap();
        assert_eq!(resolved.url, "http://localhost:8080/items");
        assert_eq!(resolved.headers[0].value, "secret-key");
        assert_eq!(
            resolved.auth,
            AuthConfig::Bearer {
                token: "secret-key".into()
            }
        );
        assert_eq!(
            resolved.body,
            RequestBody::Json(r#"{"key":"secret-key"}"#.into())
        );
        assert_eq!(resolved.tests, vec!["body.id == 42".to_string()]);
    }
}
