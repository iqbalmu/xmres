use regex::Regex;
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::model::{AssertionResult, ResponseData};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Status,
    ResponseTime,
    Header(String),
    Body(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operator {
    Exists,
    Eq(String),
    Ne(String),
    Lt(String),
    Le(String),
    Gt(String),
    Ge(String),
    Contains(String),
    Matches(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assertion {
    pub raw: String,
    pub target: Target,
    pub op: Operator,
}

impl Assertion {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CoreError::AssertionParse("empty assertion".into()));
        }

        if let Some(target_str) = trimmed.strip_suffix(" exists") {
            return Ok(Self {
                raw: trimmed.to_string(),
                target: parse_target(target_str.trim())?,
                op: Operator::Exists,
            });
        }

        type OpBuilder = fn(String) -> Operator;
        let ops: [(&str, OpBuilder); 8] = [
            ("==", Operator::Eq),
            ("!=", Operator::Ne),
            ("<=", Operator::Le),
            (">=", Operator::Ge),
            ("<", Operator::Lt),
            (">", Operator::Gt),
            (" contains ", Operator::Contains),
            (" matches ", Operator::Matches),
        ];

        for (sym, ctor) in ops {
            if let Some((lhs, rhs)) = trimmed.split_once(sym) {
                let target = parse_target(lhs.trim())?;
                let rhs = unquote(rhs.trim());
                return Ok(Self {
                    raw: trimmed.to_string(),
                    target,
                    op: ctor(rhs),
                });
            }
        }

        Err(CoreError::AssertionParse(format!(
            "unsupported assertion syntax: `{trimmed}`"
        )))
    }

    pub fn evaluate(&self, resp: Option<&ResponseData>) -> AssertionResult {
        let Some(resp) = resp else {
            return AssertionResult {
                expression: self.raw.clone(),
                passed: false,
                message: "no response available".to_string(),
            };
        };

        let actual = resolve_target(&self.target, resp);

        match &self.op {
            Operator::Exists => match actual {
                Some(v) if !v.is_empty() => AssertionResult {
                    expression: self.raw.clone(),
                    passed: true,
                    message: "exists".to_string(),
                },
                _ => AssertionResult {
                    expression: self.raw.clone(),
                    passed: false,
                    message: "expected value to exist, but it was missing".to_string(),
                },
            },
            Operator::Eq(expected) => compare_eq(&self.raw, actual.as_deref(), expected, false),
            Operator::Ne(expected) => compare_eq(&self.raw, actual.as_deref(), expected, true),
            Operator::Lt(expected) => {
                compare_num(&self.raw, actual.as_deref(), expected, |a, b| a < b)
            }
            Operator::Le(expected) => {
                compare_num(&self.raw, actual.as_deref(), expected, |a, b| a <= b)
            }
            Operator::Gt(expected) => {
                compare_num(&self.raw, actual.as_deref(), expected, |a, b| a > b)
            }
            Operator::Ge(expected) => {
                compare_num(&self.raw, actual.as_deref(), expected, |a, b| a >= b)
            }
            Operator::Contains(needle) => match actual {
                Some(hay) if hay.contains(needle.as_str()) => AssertionResult {
                    expression: self.raw.clone(),
                    passed: true,
                    message: format!("contains `{needle}`"),
                },
                Some(hay) => AssertionResult {
                    expression: self.raw.clone(),
                    passed: false,
                    message: format!("`{hay}` does not contain `{needle}`"),
                },
                None => AssertionResult {
                    expression: self.raw.clone(),
                    passed: false,
                    message: "target value missing".to_string(),
                },
            },
            Operator::Matches(pattern) => {
                let re = match Regex::new(pattern) {
                    Ok(r) => r,
                    Err(e) => {
                        return AssertionResult {
                            expression: self.raw.clone(),
                            passed: false,
                            message: format!("invalid regex `{pattern}`: {e}"),
                        };
                    }
                };
                match actual {
                    Some(val) if re.is_match(&val) => AssertionResult {
                        expression: self.raw.clone(),
                        passed: true,
                        message: format!("matched /{pattern}/"),
                    },
                    Some(val) => AssertionResult {
                        expression: self.raw.clone(),
                        passed: false,
                        message: format!("`{val}` did not match /{pattern}/"),
                    },
                    None => AssertionResult {
                        expression: self.raw.clone(),
                        passed: false,
                        message: "target value missing".to_string(),
                    },
                }
            }
        }
    }
}

pub fn evaluate_assertions(
    expressions: &[String],
    resp: Option<&ResponseData>,
) -> Vec<AssertionResult> {
    expressions
        .iter()
        .map(|expr| match Assertion::parse(expr) {
            Ok(a) => a.evaluate(resp),
            Err(e) => AssertionResult {
                expression: expr.clone(),
                passed: false,
                message: e.to_string(),
            },
        })
        .collect()
}

fn parse_target(s: &str) -> Result<Target> {
    if s == "status" {
        Ok(Target::Status)
    } else if s == "response.time" {
        Ok(Target::ResponseTime)
    } else if let Some(h) = s.strip_prefix("headers.") {
        Ok(Target::Header(h.to_string()))
    } else if s == "body" {
        Ok(Target::Body(Vec::new()))
    } else if let Some(path) = s.strip_prefix("body.") {
        let segs = path.split('.').map(ToString::to_string).collect();
        Ok(Target::Body(segs))
    } else {
        Err(CoreError::AssertionParse(format!("unknown target `{s}`")))
    }
}

fn unquote(s: &str) -> String {
    if ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
        && s.len() >= 2
    {
        return s[1..s.len() - 1].to_string();
    }
    s.to_string()
}

fn resolve_target(target: &Target, resp: &ResponseData) -> Option<String> {
    match target {
        Target::Status => Some(resp.status.to_string()),
        Target::ResponseTime => Some(resp.duration_ms.to_string()),
        Target::Header(name) => resp.header(name).map(ToString::to_string),
        Target::Body(path) => {
            if path.is_empty() {
                return Some(resp.body_text().into_owned());
            }
            let json: Value = serde_json::from_slice(&resp.body).ok()?;
            let mut cur = &json;
            for seg in path {
                cur = match cur {
                    Value::Object(map) => map.get(seg)?,
                    Value::Array(arr) => {
                        let idx: usize = seg.parse().ok()?;
                        arr.get(idx)?
                    }
                    _ => return None,
                };
            }
            Some(match cur {
                Value::String(s) => s.clone(),
                Value::Null => "null".to_string(),
                other => other.to_string(),
            })
        }
    }
}

fn compare_eq(raw: &str, actual: Option<&str>, expected: &str, negate: bool) -> AssertionResult {
    match actual {
        Some(a) => {
            let eq = a == expected;
            let passed = if negate { !eq } else { eq };
            AssertionResult {
                expression: raw.to_string(),
                passed,
                message: if passed {
                    format!("actual `{a}`")
                } else {
                    format!("expected `{expected}`, got `{a}`")
                },
            }
        }
        None => AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: "target value missing".to_string(),
        },
    }
}

fn compare_num<F>(raw: &str, actual: Option<&str>, expected: &str, cmp: F) -> AssertionResult
where
    F: FnOnce(f64, f64) -> bool,
{
    let Some(a_str) = actual else {
        return AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: "target value missing".to_string(),
        };
    };
    let Ok(a) = a_str.parse::<f64>() else {
        return AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: format!("actual `{a_str}` is not a number"),
        };
    };
    let Ok(b) = expected.parse::<f64>() else {
        return AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: format!("expected `{expected}` is not a number"),
        };
    };
    let passed = cmp(a, b);
    AssertionResult {
        expression: raw.to_string(),
        passed,
        message: format!("actual={a}, expected={b}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_resp() -> ResponseData {
        ResponseData {
            status: 200,
            status_text: "OK".into(),
            headers: vec![("content-type".into(), "application/json".into())],
            body: br#"{"data":{"id":42,"name":"ada"},"items":["a","b"]}"#.to_vec(),
            size_bytes: 50,
            duration_ms: 120,
            protocol: "HTTP/1.1".into(),
            cookies: vec![],
        }
    }

    #[test]
    fn evaluates_status_timing_headers_and_json_body() {
        let resp = sample_resp();
        let exprs = vec![
            "status == 200".into(),
            "response.time < 500".into(),
            "headers.content-type contains \"application/json\"".into(),
            "body.data.id == 42".into(),
            "body.data.name matches \"^a.*\"".into(),
            "body.items.1 == \"b\"".into(),
            "body.data exists".into(),
        ];

        let results = evaluate_assertions(&exprs, Some(&resp));
        assert!(results.iter().all(|r| r.passed), "{results:?}");
    }

    #[test]
    fn reports_failed_assertions_cleanly() {
        let resp = sample_resp();
        let results = evaluate_assertions(&["status == 404".into()], Some(&resp));
        assert!(!results[0].passed);
        assert!(results[0].message.contains("200"));
    }
}
