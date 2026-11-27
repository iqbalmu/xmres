use regex::Regex;
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::model::{AssertionResult, ResponseData};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathSegment {
    Key(String),
    Index(usize),
    Length,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Status,
    ResponseTime,
    Ttfb,
    Size,
    Header(String),
    Body(Vec<PathSegment>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    DurationMs(f64),
    Str(String),
}

impl Eq for Literal {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operator {
    Exists,
    NotExists,
    Eq(Literal),
    Ne(Literal),
    Lt(Literal),
    Le(Literal),
    Gt(Literal),
    Ge(Literal),
    Contains(String),
    Matches(String),
    In(Vec<Literal>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assertion {
    pub raw: String,
    pub target: Target,
    pub op: Operator,
}

#[derive(Debug, Clone)]
enum ResolvedValue {
    Missing,
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    Json(Value),
}

impl ResolvedValue {
    fn from_json(v: &Value) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Self::Int(i128::from(i))
                } else if let Some(u) = n.as_u64() {
                    Self::Int(i128::from(u))
                } else {
                    Self::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            Value::String(s) => Self::Str(s.clone()),
            other => Self::Json(other.clone()),
        }
    }

    fn display_text(&self) -> String {
        match self {
            Self::Missing => "<missing>".to_string(),
            Self::Null => "null".to_string(),
            Self::Bool(b) => b.to_string(),
            Self::Int(i) => i.to_string(),
            Self::Float(f) => f.to_string(),
            Self::Str(s) => s.clone(),
            Self::Json(v) => v.to_string(),
        }
    }

    fn as_str_for_text_ops(&self) -> Option<String> {
        match self {
            Self::Missing | Self::Null => None,
            Self::Str(s) => Some(s.clone()),
            Self::Bool(b) => Some(b.to_string()),
            Self::Int(i) => Some(i.to_string()),
            Self::Float(f) => Some(f.to_string()),
            Self::Json(v) => Some(v.to_string()),
        }
    }
}

impl Assertion {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CoreError::AssertionParse("empty assertion".into()));
        }

        // Optional leading `expect ` prefix per spec.
        let expr = trimmed
            .strip_prefix("expect ")
            .map(str::trim_start)
            .unwrap_or(trimmed);

        let (lhs, rest) = split_target_and_rest(expr)?;
        let target = parse_target(lhs)?;
        let op = parse_operator(rest)?;

        Ok(Self {
            raw: trimmed.to_string(),
            target,
            op,
        })
    }

    pub fn evaluate(&self, resp: Option<&ResponseData>) -> AssertionResult {
        let parsed_json = resp.and_then(|r| serde_json::from_slice::<Value>(&r.body).ok());
        self.evaluate_with_json(resp, parsed_json.as_ref())
    }

    fn evaluate_with_json(
        &self,
        resp: Option<&ResponseData>,
        parsed_json: Option<&Value>,
    ) -> AssertionResult {
        let Some(resp) = resp else {
            return AssertionResult {
                expression: self.raw.clone(),
                passed: false,
                message: "no response available".to_string(),
            };
        };

        let actual = resolve_target(&self.target, resp, parsed_json);

        match &self.op {
            Operator::Exists => match actual {
                ResolvedValue::Missing => AssertionResult {
                    expression: self.raw.clone(),
                    passed: false,
                    message: "expected value to exist, but it was missing".to_string(),
                },
                ResolvedValue::Null => AssertionResult {
                    expression: self.raw.clone(),
                    passed: false,
                    message: "expected value to exist, but it was null".to_string(),
                },
                _ => AssertionResult {
                    expression: self.raw.clone(),
                    passed: true,
                    message: "exists".to_string(),
                },
            },
            Operator::NotExists => match actual {
                ResolvedValue::Missing | ResolvedValue::Null => AssertionResult {
                    expression: self.raw.clone(),
                    passed: true,
                    message: "does not exist".to_string(),
                },
                other => AssertionResult {
                    expression: self.raw.clone(),
                    passed: false,
                    message: format!("expected missing/null, got `{}`", other.display_text()),
                },
            },
            Operator::Eq(expected) => compare_eq(&self.raw, &actual, expected, false),
            Operator::Ne(expected) => compare_eq(&self.raw, &actual, expected, true),
            Operator::Lt(expected) => compare_ord(&self.raw, &actual, expected, OrdOp::Lt),
            Operator::Le(expected) => compare_ord(&self.raw, &actual, expected, OrdOp::Le),
            Operator::Gt(expected) => compare_ord(&self.raw, &actual, expected, OrdOp::Gt),
            Operator::Ge(expected) => compare_ord(&self.raw, &actual, expected, OrdOp::Ge),
            Operator::Contains(needle) => match actual.as_str_for_text_ops() {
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
                match actual.as_str_for_text_ops() {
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
            Operator::In(items) => {
                if matches!(actual, ResolvedValue::Missing) {
                    return AssertionResult {
                        expression: self.raw.clone(),
                        passed: false,
                        message: "target value missing".to_string(),
                    };
                }
                let matched = items.iter().any(|lit| values_equal(&actual, lit));
                AssertionResult {
                    expression: self.raw.clone(),
                    passed: matched,
                    message: if matched {
                        format!("actual `{}` matched set", actual.display_text())
                    } else {
                        format!("actual `{}` not in expected set", actual.display_text())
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
    let parsed_json = resp.and_then(|r| serde_json::from_slice::<Value>(&r.body).ok());
    expressions
        .iter()
        .map(|expr| match Assertion::parse(expr) {
            Ok(a) => a.evaluate_with_json(resp, parsed_json.as_ref()),
            Err(e) => AssertionResult {
                expression: expr.clone(),
                passed: false,
                message: e.to_string(),
            },
        })
        .collect()
}

fn split_target_and_rest(expr: &str) -> Result<(&str, &str)> {
    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_whitespace() || matches!(ch, '=' | '!' | '<' | '>') {
            break;
        }
        i += 1;
    }
    if i == 0 {
        return Err(CoreError::AssertionParse(format!(
            "missing target in `{expr}`"
        )));
    }
    let lhs = &expr[..i];
    let rest = expr[i..].trim_start();
    if rest.is_empty() {
        return Err(CoreError::AssertionParse(format!(
            "missing operator in `{expr}`"
        )));
    }
    Ok((lhs, rest))
}

fn parse_operator(rest: &str) -> Result<Operator> {
    if rest == "exists" {
        return Ok(Operator::Exists);
    }
    if rest == "not exists" || rest == "!exists" {
        return Ok(Operator::NotExists);
    }

    if let Some(rhs) = rest.strip_prefix("==") {
        return Ok(Operator::Eq(parse_literal(rhs.trim())?));
    }
    if let Some(rhs) = rest.strip_prefix("!=") {
        return Ok(Operator::Ne(parse_literal(rhs.trim())?));
    }
    if let Some(rhs) = rest.strip_prefix("<=") {
        return Ok(Operator::Le(parse_literal(rhs.trim())?));
    }
    if let Some(rhs) = rest.strip_prefix(">=") {
        return Ok(Operator::Ge(parse_literal(rhs.trim())?));
    }
    if let Some(rhs) = rest.strip_prefix('<') {
        return Ok(Operator::Lt(parse_literal(rhs.trim())?));
    }
    if let Some(rhs) = rest.strip_prefix('>') {
        return Ok(Operator::Gt(parse_literal(rhs.trim())?));
    }
    if let Some(rhs) = strip_keyword(rest, "contains") {
        return Ok(Operator::Contains(parse_string_arg(rhs.trim())?));
    }
    if let Some(rhs) = strip_keyword(rest, "matches") {
        return Ok(Operator::Matches(parse_string_arg(rhs.trim())?));
    }
    if let Some(rhs) = strip_keyword(rest, "in") {
        return Ok(Operator::In(parse_list_literal(rhs.trim())?));
    }

    Err(CoreError::AssertionParse(format!(
        "unsupported operator in `{rest}`"
    )))
}

fn strip_keyword<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let after = s.strip_prefix(kw)?;
    if after.starts_with(char::is_whitespace) {
        Some(after.trim_start())
    } else {
        None
    }
}

fn parse_target(s: &str) -> Result<Target> {
    if s == "status" {
        Ok(Target::Status)
    } else if s == "response.time" || s == "duration" {
        Ok(Target::ResponseTime)
    } else if s == "response.ttfb" || s == "ttfb" {
        Ok(Target::Ttfb)
    } else if s == "response.size" || s == "size" {
        Ok(Target::Size)
    } else if let Some(h) = s
        .strip_prefix("headers.")
        .or_else(|| s.strip_prefix("header."))
    {
        if h.is_empty() {
            return Err(CoreError::AssertionParse("empty header target".into()));
        }
        Ok(Target::Header(h.to_string()))
    } else if s == "body" {
        Ok(Target::Body(Vec::new()))
    } else if let Some(path) = s.strip_prefix("body.") {
        Ok(Target::Body(parse_body_path(path)?))
    } else if let Some(path) = s.strip_prefix("body[") {
        Ok(Target::Body(parse_body_path(&format!("[{path}"))?))
    } else {
        Err(CoreError::AssertionParse(format!("unknown target `{s}`")))
    }
}

fn parse_body_path(path: &str) -> Result<Vec<PathSegment>> {
    let mut segs = Vec::new();
    let chars: Vec<char> = path.chars().collect();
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
                return Err(CoreError::AssertionParse(format!(
                    "unclosed `[` in body path `{path}`"
                )));
            }
            let idx_str: String = chars[start..i].iter().collect();
            let idx: usize = idx_str.trim().parse().map_err(|_| {
                CoreError::AssertionParse(format!("invalid array index `{idx_str}`"))
            })?;
            segs.push(PathSegment::Index(idx));
            i += 1;
        } else {
            let start = i;
            while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            if token.is_empty() {
                continue;
            }
            if token == "length" && i >= chars.len() {
                segs.push(PathSegment::Length);
            } else if let Ok(idx) = token.parse::<usize>() {
                segs.push(PathSegment::Index(idx));
            } else {
                segs.push(PathSegment::Key(token));
            }
        }
    }

    if segs.is_empty() {
        return Err(CoreError::AssertionParse(format!(
            "empty body path `{path}`"
        )));
    }
    Ok(segs)
}

fn parse_string_arg(s: &str) -> Result<String> {
    if s.is_empty() {
        return Err(CoreError::AssertionParse("missing operand".into()));
    }
    if let Some(unquoted) = parse_quoted(s)? {
        Ok(unquoted)
    } else {
        Ok(s.to_string())
    }
}

fn parse_quoted(s: &str) -> Result<Option<String>> {
    let mut chars = s.chars();
    let Some(quote) = chars.next() else {
        return Ok(None);
    };
    if quote != '"' && quote != '\'' {
        return Ok(None);
    }

    let mut out = String::new();
    let mut escaped = false;
    let mut closed = false;

    for ch in chars {
        if closed {
            if !ch.is_whitespace() {
                return Err(CoreError::AssertionParse(format!(
                    "unexpected trailing characters after quoted string in `{s}`"
                )));
            }
            continue;
        }
        if escaped {
            match ch {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            closed = true;
        } else {
            out.push(ch);
        }
    }

    if !closed {
        return Err(CoreError::AssertionParse(format!(
            "unterminated string literal `{s}`"
        )));
    }
    Ok(Some(out))
}

fn parse_literal(s: &str) -> Result<Literal> {
    if s.is_empty() {
        return Err(CoreError::AssertionParse("missing expected value".into()));
    }
    if let Some(unquoted) = parse_quoted(s)? {
        return Ok(Literal::Str(unquoted));
    }
    if s == "null" {
        return Ok(Literal::Null);
    }
    if s == "true" {
        return Ok(Literal::Bool(true));
    }
    if s == "false" {
        return Ok(Literal::Bool(false));
    }
    if let Some(ms) = s.strip_suffix("ms")
        && let Ok(v) = ms.trim().parse::<f64>()
    {
        return Ok(Literal::DurationMs(v));
    }
    if let Some(sec) = s.strip_suffix('s')
        && !sec.is_empty()
        && let Ok(v) = sec.trim().parse::<f64>()
    {
        return Ok(Literal::DurationMs(v * 1000.0));
    }
    if let Ok(i) = s.parse::<i128>() {
        return Ok(Literal::Int(i));
    }
    if let Ok(f) = s.parse::<f64>() {
        return Ok(Literal::Float(f));
    }
    Ok(Literal::Str(s.to_string()))
}

fn parse_list_literal(s: &str) -> Result<Vec<Literal>> {
    let inner = s
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or_else(|| CoreError::AssertionParse(format!("expected `[...]` list, got `{s}`")))?;

    if inner.trim().is_empty() {
        return Ok(Vec::new());
    }

    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    let mut escaped = false;

    for ch in inner.chars() {
        if let Some(q) = in_quote {
            cur.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            cur.push(ch);
        } else if ch == ',' {
            items.push(parse_literal(cur.trim())?);
            cur.clear();
        } else {
            cur.push(ch);
        }
    }

    if !cur.trim().is_empty() {
        items.push(parse_literal(cur.trim())?);
    }
    Ok(items)
}

fn resolve_target(
    target: &Target,
    resp: &ResponseData,
    parsed_json: Option<&Value>,
) -> ResolvedValue {
    match target {
        Target::Status => ResolvedValue::Int(i128::from(resp.status)),
        Target::ResponseTime => ResolvedValue::Int(i128::from(resp.duration_ms)),
        Target::Ttfb => match resp.ttfb_ms {
            Some(ms) => ResolvedValue::Int(i128::from(ms)),
            None => ResolvedValue::Missing,
        },
        Target::Size => ResolvedValue::Int(resp.size_bytes as i128),
        Target::Header(name) => {
            let vals = resp.headers_all(name);
            if vals.is_empty() {
                ResolvedValue::Missing
            } else {
                ResolvedValue::Str(vals.join(", "))
            }
        }
        Target::Body(path) => {
            if path.is_empty() {
                return ResolvedValue::Str(resp.body_text().into_owned());
            }
            let Some(json) = parsed_json else {
                return ResolvedValue::Missing;
            };
            let mut cur = json;
            for (idx, seg) in path.iter().enumerate() {
                match seg {
                    PathSegment::Length => {
                        return match cur {
                            Value::Array(arr) => ResolvedValue::Int(arr.len() as i128),
                            Value::String(s) => ResolvedValue::Int(s.chars().count() as i128),
                            Value::Object(map) => {
                                if let Some(val) = map.get("length")
                                    && idx + 1 < path.len()
                                {
                                    cur = val;
                                    continue;
                                }
                                if let Some(val) = map.get("length") {
                                    ResolvedValue::from_json(val)
                                } else {
                                    ResolvedValue::Int(map.len() as i128)
                                }
                            }
                            _ => ResolvedValue::Missing,
                        };
                    }
                    PathSegment::Key(k) => {
                        let Some(next) = cur.as_object().and_then(|m| m.get(k)) else {
                            return ResolvedValue::Missing;
                        };
                        cur = next;
                    }
                    PathSegment::Index(n) => match cur {
                        Value::Array(arr) => {
                            let Some(next) = arr.get(*n) else {
                                return ResolvedValue::Missing;
                            };
                            cur = next;
                        }
                        Value::Object(map) => {
                            let Some(next) = map.get(&n.to_string()) else {
                                return ResolvedValue::Missing;
                            };
                            cur = next;
                        }
                        _ => return ResolvedValue::Missing,
                    },
                }
            }
            ResolvedValue::from_json(cur)
        }
    }
}

fn values_equal(actual: &ResolvedValue, expected: &Literal) -> bool {
    match (actual, expected) {
        (ResolvedValue::Null, Literal::Null) => true,
        (ResolvedValue::Bool(a), Literal::Bool(b)) => a == b,
        (ResolvedValue::Int(a), Literal::Int(b)) => a == b,
        (ResolvedValue::Int(a), Literal::Float(b))
        | (ResolvedValue::Int(a), Literal::DurationMs(b)) => (*a as f64 - *b).abs() < f64::EPSILON,
        (ResolvedValue::Float(a), Literal::Int(b)) => (*a - *b as f64).abs() < f64::EPSILON,
        (ResolvedValue::Float(a), Literal::Float(b))
        | (ResolvedValue::Float(a), Literal::DurationMs(b)) => (*a - *b).abs() < f64::EPSILON,
        (ResolvedValue::Str(a), Literal::Str(b)) => a == b,
        _ => false,
    }
}

fn format_literal(lit: &Literal) -> String {
    match lit {
        Literal::Null => "null".into(),
        Literal::Bool(b) => b.to_string(),
        Literal::Int(i) => i.to_string(),
        Literal::Float(f) => f.to_string(),
        Literal::DurationMs(ms) => format!("{ms}ms"),
        Literal::Str(s) => format!("\"{s}\""),
    }
}

fn compare_eq(
    raw: &str,
    actual: &ResolvedValue,
    expected: &Literal,
    negate: bool,
) -> AssertionResult {
    if matches!(actual, ResolvedValue::Missing) {
        return AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: "target value missing".to_string(),
        };
    }

    let eq = values_equal(actual, expected);
    let passed = if negate { !eq } else { eq };
    let actual_disp = actual.display_text();
    let expected_disp = format_literal(expected);

    AssertionResult {
        expression: raw.to_string(),
        passed,
        message: if passed {
            format!("actual `{actual_disp}`")
        } else if negate {
            format!("expected not `{expected_disp}`, got `{actual_disp}`")
        } else {
            format!("expected `{expected_disp}`, got `{actual_disp}`")
        },
    }
}

#[derive(Clone, Copy)]
enum OrdOp {
    Lt,
    Le,
    Gt,
    Ge,
}

fn compare_ord(
    raw: &str,
    actual: &ResolvedValue,
    expected: &Literal,
    op: OrdOp,
) -> AssertionResult {
    if matches!(actual, ResolvedValue::Missing) {
        return AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: "target value missing".to_string(),
        };
    }

    // Prefer exact i128 comparison when both sides are integers.
    if let (ResolvedValue::Int(a), Literal::Int(b)) = (actual, expected) {
        let passed = match op {
            OrdOp::Lt => a < b,
            OrdOp::Le => a <= b,
            OrdOp::Gt => a > b,
            OrdOp::Ge => a >= b,
        };
        return AssertionResult {
            expression: raw.to_string(),
            passed,
            message: format!("actual={a}, expected={b}"),
        };
    }

    let Some(a) = (match actual {
        ResolvedValue::Int(i) => Some(*i as f64),
        ResolvedValue::Float(f) => Some(*f),
        ResolvedValue::Str(s) => s.parse::<f64>().ok(),
        _ => None,
    }) else {
        return AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: format!("actual `{}` is not a number", actual.display_text()),
        };
    };

    let Some(b) = (match expected {
        Literal::Int(i) => Some(*i as f64),
        Literal::Float(f) | Literal::DurationMs(f) => Some(*f),
        Literal::Str(s) => s.parse::<f64>().ok(),
        _ => None,
    }) else {
        return AssertionResult {
            expression: raw.to_string(),
            passed: false,
            message: format!("expected `{}` is not a number", format_literal(expected)),
        };
    };

    let passed = match op {
        OrdOp::Lt => a < b,
        OrdOp::Le => a <= b,
        OrdOp::Gt => a > b,
        OrdOp::Ge => a >= b,
    };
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
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("link".into(), "<https://example.com?a==b>; rel=next".into()),
            ],
            body: br#"{"data":{"id":42,"name":"ada","empty":"","nullable":null,"html":"<p>ok exists</p>"},"items":["a","b"]}"#.to_vec(),
            size_bytes: 98,
            duration_ms: 120,
            ttfb_ms: Some(45),
            timing: None,
            truncated: false,
            protocol: "HTTP/1.1".into(),
            cookies: vec![],
        }
    }

    #[test]
    fn evaluates_status_timing_headers_and_json_body() {
        let resp = sample_resp();
        let exprs = vec![
            "status == 200".into(),
            "expect status in [200, 201, 204]".into(),
            "response.time < 500ms".into(),
            "response.ttfb < 100ms".into(),
            "response.size > 10".into(),
            "headers.content-type contains \"application/json\"".into(),
            "header.link contains \"a==b\"".into(),
            "body.data.id == 42".into(),
            "body.data.name matches \"^a.*\"".into(),
            "body.items[1] == \"b\"".into(),
            "body.items.1 == \"b\"".into(),
            "body.items.length == 2".into(),
            "body.data.html contains \"<p>\"".into(),
            "body.data.html == \"<p>ok exists</p>\"".into(),
            "body.data exists".into(),
            "body.data.empty exists".into(),
            "body.data.nullable not exists".into(),
        ];

        let results = evaluate_assertions(&exprs, Some(&resp));
        assert!(results.iter().all(|r| r.passed), "{results:?}");
    }

    #[test]
    fn enforces_strict_null_and_type_semantics() {
        let resp = sample_resp();
        let results = evaluate_assertions(
            &[
                "body.data.nullable exists".into(),
                "body.data.id == \"42\"".into(),
                "status == 404".into(),
            ],
            Some(&resp),
        );
        assert!(!results[0].passed, "null must fail exists");
        assert!(!results[1].passed, "number 42 must not equal string \"42\"");
        assert!(!results[2].passed);
        assert!(results[2].message.contains("200"));
    }
}
