//! Deterministic OpenAPI 3.0 / 3.1 response contract validation.

use std::collections::HashSet;

use openapiv3::{
    AdditionalProperties, OpenAPI, Operation, PathItem, ReferenceOr, Response, Schema, SchemaKind,
    StatusCode, Type,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{AssertionResult, HttpMethod, ResponseData};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractValidationReport {
    pub matched_operation: Option<String>,
    pub passed: bool,
    pub checks: Vec<AssertionResult>,
}

/// Validates an HTTP `ResponseData` against the matching operation in an `OpenAPI` spec.
pub fn validate_response_against_spec(
    spec: &OpenAPI,
    method: HttpMethod,
    resolved_url: &str,
    resp: &ResponseData,
) -> ContractValidationReport {
    let req_path = extract_request_path(spec, resolved_url);
    let Some((matched_template, operation)) = find_matching_operation(spec, method, &req_path)
    else {
        let check = AssertionResult {
            expression: format!("[contract] {method} {req_path}"),
            passed: false,
            message: format!("no matching OpenAPI operation for `{method} {req_path}`"),
        };
        return ContractValidationReport {
            matched_operation: None,
            passed: false,
            checks: vec![check],
        };
    };

    let op_label = format!("{method} {matched_template}");
    let mut checks = Vec::new();

    let Some(oapi_resp) = find_matching_response(spec, operation, resp.status) else {
        checks.push(AssertionResult {
            expression: format!("[contract] status {} in {}", resp.status, op_label),
            passed: false,
            message: format!("status {} is not documented for `{op_label}`", resp.status),
        });
        return ContractValidationReport {
            matched_operation: Some(op_label),
            passed: false,
            checks,
        };
    };

    checks.push(AssertionResult {
        expression: format!("[contract] status {} defined", resp.status),
        passed: true,
        message: format!("matched `{op_label}`"),
    });

    if !oapi_resp.content.is_empty() {
        let content_type = resp
            .header("content-type")
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();

        let matched_media = oapi_resp
            .content
            .iter()
            .find(|(mt, _)| media_type_matches(mt, &content_type));

        match matched_media {
            Some((mt, media)) => {
                checks.push(AssertionResult {
                    expression: format!("[contract] Content-Type `{mt}`"),
                    passed: true,
                    message: format!("got `{content_type}`"),
                });

                if is_json_media_type(mt)
                    && let Some(schema_ref) = &media.schema
                {
                    match serde_json::from_slice::<Value>(&resp.body) {
                        Ok(json_val) => {
                            let mut errors = Vec::new();
                            let mut visited_refs = HashSet::new();
                            validate_json_against_schema(
                                spec,
                                schema_ref,
                                &json_val,
                                "body",
                                &mut visited_refs,
                                &mut errors,
                            );
                            if errors.is_empty() {
                                checks.push(AssertionResult {
                                    expression: "[contract] response schema valid".into(),
                                    passed: true,
                                    message: "matches OpenAPI schema".into(),
                                });
                            } else {
                                for err in errors {
                                    checks.push(AssertionResult {
                                        expression: "[contract] response schema valid".into(),
                                        passed: false,
                                        message: err,
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            checks.push(AssertionResult {
                                expression: "[contract] response JSON body".into(),
                                passed: false,
                                message: format!("invalid JSON body: {e}"),
                            });
                        }
                    }
                }
            }
            None => {
                let expected: Vec<&str> = oapi_resp.content.keys().map(String::as_str).collect();
                checks.push(AssertionResult {
                    expression: "[contract] Content-Type valid".into(),
                    passed: false,
                    message: format!(
                        "expected one of [{}], got `{}`",
                        expected.join(", "),
                        if content_type.is_empty() {
                            "<missing>"
                        } else {
                            &content_type
                        }
                    ),
                });
            }
        }
    }

    let passed = checks.iter().all(|c| c.passed);
    ContractValidationReport {
        matched_operation: Some(op_label),
        passed,
        checks,
    }
}

fn extract_request_path(spec: &OpenAPI, resolved_url: &str) -> String {
    let raw_path = if let Ok(parsed) = url::Url::parse(resolved_url) {
        parsed.path().to_string()
    } else {
        resolved_url
            .split('?')
            .next()
            .unwrap_or(resolved_url)
            .to_string()
    };

    for server in &spec.servers {
        let server_path = if let Ok(u) = url::Url::parse(&server.url) {
            u.path().trim_end_matches('/').to_string()
        } else {
            server.url.trim_end_matches('/').to_string()
        };
        if !server_path.is_empty() && server_path != "/" && raw_path.starts_with(&server_path) {
            let stripped = &raw_path[server_path.len()..];
            if stripped.is_empty() {
                return "/".to_string();
            }
            if stripped.starts_with('/') {
                return stripped.to_string();
            }
        }
    }

    if raw_path.is_empty() {
        "/".to_string()
    } else {
        raw_path
    }
}

fn find_matching_operation<'a>(
    spec: &'a OpenAPI,
    method: HttpMethod,
    req_path: &str,
) -> Option<(&'a str, &'a Operation)> {
    let req_segs: Vec<&str> = req_path.trim_matches('/').split('/').collect();
    let mut best: Option<(usize, usize, &'a str, &'a Operation)> = None;

    for (template, item_ref) in &spec.paths.paths {
        let Some(item) = resolve_path_item(spec, item_ref) else {
            continue;
        };
        let Some(op) = operation_for_method(item, method) else {
            continue;
        };
        let tmpl_segs: Vec<&str> = template.trim_matches('/').split('/').collect();
        if tmpl_segs.len() != req_segs.len() {
            continue;
        }
        let mut exact_matches = 0usize;
        let mut param_matches = 0usize;
        let mut matched = true;
        for (t, r) in tmpl_segs.iter().zip(req_segs.iter()) {
            if t.starts_with('{') && t.ends_with('}') && !r.is_empty() {
                param_matches += 1;
            } else if t == r {
                exact_matches += 1;
            } else {
                matched = false;
                break;
            }
        }
        if !matched {
            continue;
        }
        let better = match best {
            None => true,
            Some((best_exact, best_param, _, _)) => {
                (exact_matches, usize::MAX - param_matches)
                    > (best_exact, usize::MAX - best_param)
            }
        };
        if better {
            best = Some((exact_matches, param_matches, template.as_str(), op));
        }
    }

    best.map(|(_, _, t, op)| (t, op))
}

fn resolve_path_item<'a>(
    spec: &'a OpenAPI,
    item_ref: &'a ReferenceOr<PathItem>,
) -> Option<&'a PathItem> {
    match item_ref {
        ReferenceOr::Item(item) => Some(item),
        ReferenceOr::Reference { reference } => {
            let key = reference.strip_prefix("#/paths/")?;
            let decoded = key.replace("~1", "/").replace("~0", "~");
            match spec.paths.paths.get(&decoded)? {
                ReferenceOr::Item(item) => Some(item),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn operation_for_method(item: &PathItem, method: HttpMethod) -> Option<&Operation> {
    match method {
        HttpMethod::Get => item.get.as_ref(),
        HttpMethod::Post => item.post.as_ref(),
        HttpMethod::Put => item.put.as_ref(),
        HttpMethod::Patch => item.patch.as_ref(),
        HttpMethod::Delete => item.delete.as_ref(),
        HttpMethod::Head => item.head.as_ref(),
        HttpMethod::Options => item.options.as_ref(),
    }
}

fn find_matching_response<'a>(
    spec: &'a OpenAPI,
    op: &'a Operation,
    status: u16,
) -> Option<&'a Response> {
    let range = status / 100;
    let resp_ref = op
        .responses
        .responses
        .get(&StatusCode::Code(status))
        .or_else(|| op.responses.responses.get(&StatusCode::Range(range)))
        .or(op.responses.default.as_ref())?;

    resolve_response(spec, resp_ref)
}

fn resolve_response<'a>(
    spec: &'a OpenAPI,
    resp_ref: &'a ReferenceOr<Response>,
) -> Option<&'a Response> {
    match resp_ref {
        ReferenceOr::Item(r) => Some(r),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/responses/")?;
            let comps = spec.components.as_ref()?;
            match comps.responses.get(name)? {
                ReferenceOr::Item(r) => Some(r),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn resolve_schema<'a>(
    spec: &'a OpenAPI,
    schema_ref: &'a ReferenceOr<Schema>,
) -> Option<(Option<&'a str>, &'a Schema)> {
    match schema_ref {
        ReferenceOr::Item(s) => Some((None, s)),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/schemas/")?;
            let comps = spec.components.as_ref()?;
            match comps.schemas.get(name)? {
                ReferenceOr::Item(s) => Some((Some(reference.as_str()), s)),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn media_type_matches(spec_mt: &str, actual_ct: &str) -> bool {
    let spec_lower = spec_mt.trim().to_ascii_lowercase();
    if spec_lower == "*/*" || spec_lower == actual_ct {
        return true;
    }
    if let Some((spec_type, spec_sub)) = spec_lower.split_once('/')
        && let Some((act_type, _)) = actual_ct.split_once('/')
        && spec_sub == "*"
        && spec_type == act_type
    {
        return true;
    }
    false
}

fn is_json_media_type(mt: &str) -> bool {
    let lower = mt.to_ascii_lowercase();
    lower == "application/json" || lower.ends_with("+json")
}

fn validate_json_against_schema(
    spec: &OpenAPI,
    schema_ref: &ReferenceOr<Schema>,
    value: &Value,
    path: &str,
    visited_refs: &mut HashSet<String>,
    errors: &mut Vec<String>,
) {
    let Some((ref_key, schema)) = resolve_schema(spec, schema_ref) else {
        if let ReferenceOr::Reference { reference } = schema_ref {
            errors.push(format!("{path}: unresolved schema reference `{reference}`"));
        }
        return;
    };

    if let Some(rk) = ref_key {
        if visited_refs.contains(rk) {
            return;
        }
        visited_refs.insert(rk.to_string());
    }

    if value.is_null() {
        if !schema.schema_data.nullable {
            errors.push(format!("{path}: value is null but schema is not nullable"));
        }
        if let Some(rk) = ref_key {
            visited_refs.remove(rk);
        }
        return;
    }

    match &schema.schema_kind {
        SchemaKind::Type(ty) => match ty {
            Type::String(st) => {
                let Some(s) = value.as_str() else {
                    errors.push(format!("{path}: expected string, got {}", json_type_name(value)));
                    if let Some(rk) = ref_key {
                        visited_refs.remove(rk);
                    }
                    return;
                };
                if !st.enumeration.is_empty()
                    && !st
                        .enumeration
                        .iter()
                        .any(|opt| opt.as_deref() == Some(s))
                {
                    errors.push(format!("{path}: value `{s}` is not in allowed enum"));
                }
            }
            Type::Integer(it) => {
                let Some(n) = value.as_i64() else {
                    errors.push(format!("{path}: expected integer, got {}", json_type_name(value)));
                    if let Some(rk) = ref_key {
                        visited_refs.remove(rk);
                    }
                    return;
                };
                if !it.enumeration.is_empty() && !it.enumeration.contains(&Some(n)) {
                    errors.push(format!("{path}: integer `{n}` is not in allowed enum"));
                }
            }
            Type::Number(_) => {
                if !value.is_number() {
                    errors.push(format!("{path}: expected number, got {}", json_type_name(value)));
                }
            }
            Type::Boolean(_) => {
                if !value.is_boolean() {
                    errors.push(format!("{path}: expected boolean, got {}", json_type_name(value)));
                }
            }
            Type::Array(arr) => {
                let Some(items) = value.as_array() else {
                    errors.push(format!("{path}: expected array, got {}", json_type_name(value)));
                    if let Some(rk) = ref_key {
                        visited_refs.remove(rk);
                    }
                    return;
                };
                if let Some(item_schema) = &arr.items {
                    let unboxed = match item_schema {
                        ReferenceOr::Item(b) => ReferenceOr::Item(b.as_ref().clone()),
                        ReferenceOr::Reference { reference } => ReferenceOr::Reference {
                            reference: reference.clone(),
                        },
                    };
                    for (idx, item) in items.iter().enumerate() {
                        validate_json_against_schema(
                            spec,
                            &unboxed,
                            item,
                            &format!("{path}[{idx}]"),
                            visited_refs,
                            errors,
                        );
                    }
                }
            }
            Type::Object(obj) => {
                let Some(map) = value.as_object() else {
                    errors.push(format!("{path}: expected object, got {}", json_type_name(value)));
                    if let Some(rk) = ref_key {
                        visited_refs.remove(rk);
                    }
                    return;
                };
                for req_field in &obj.required {
                    if !map.contains_key(req_field) {
                        errors.push(format!("{path}.{req_field}: missing required field"));
                    }
                }
                for (prop_name, prop_schema) in &obj.properties {
                    if let Some(prop_val) = map.get(prop_name) {
                        let unboxed = match prop_schema {
                            ReferenceOr::Item(b) => ReferenceOr::Item(b.as_ref().clone()),
                            ReferenceOr::Reference { reference } => ReferenceOr::Reference {
                                reference: reference.clone(),
                            },
                        };
                        validate_json_against_schema(
                            spec,
                            &unboxed,
                            prop_val,
                            &format!("{path}.{prop_name}"),
                            visited_refs,
                            errors,
                        );
                    }
                }
                if let Some(AdditionalProperties::Any(false)) = &obj.additional_properties {
                    for k in map.keys() {
                        if !obj.properties.contains_key(k) {
                            errors.push(format!("{path}.{k}: unexpected additional property"));
                        }
                    }
                }
            }
        },
        SchemaKind::AllOf { all_of } => {
            for sub in all_of {
                validate_json_against_schema(spec, sub, value, path, visited_refs, errors);
            }
        }
        SchemaKind::OneOf { one_of } => {
            let mut match_count = 0usize;
            for sub in one_of {
                let mut sub_errors = Vec::new();
                validate_json_against_schema(spec, sub, value, path, visited_refs, &mut sub_errors);
                if sub_errors.is_empty() {
                    match_count += 1;
                }
            }
            if match_count != 1 {
                errors.push(format!(
                    "{path}: expected value to match exactly 1 oneOf schema, matched {match_count}"
                ));
            }
        }
        SchemaKind::AnyOf { any_of } => {
            let any_matched = any_of.iter().any(|sub| {
                let mut sub_errors = Vec::new();
                validate_json_against_schema(spec, sub, value, path, visited_refs, &mut sub_errors);
                sub_errors.is_empty()
            });
            if !any_matched {
                errors.push(format!("{path}: value did not match any anyOf schema"));
            }
        }
        SchemaKind::Not { .. } | SchemaKind::Any(_) => {}
    }

    if let Some(rk) = ref_key {
        visited_refs.remove(rk);
    }
}

fn json_type_name(val: &Value) -> &'static str {
    match val {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openapi::parse_openapi;

    const SAMPLE_SPEC: &str = r##"
openapi: "3.0.3"
info:
  title: Users API
  version: "1.0.0"
servers:
  - url: https://api.example.com/v1
paths:
  /users/{id}:
    get:
      responses:
        "200":
          description: User found
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/User"
components:
  schemas:
    User:
      type: object
      required: [id, email]
      properties:
        id:
          type: integer
        email:
          type: string
        role:
          type: string
          enum: [admin, member]
"##;

    fn make_resp(status: u16, ct: &str, body: &str) -> ResponseData {
        ResponseData {
            status,
            status_text: "OK".into(),
            headers: vec![("content-type".into(), ct.into())],
            body: body.as_bytes().to_vec(),
            size_bytes: body.len(),
            duration_ms: 25,
            ttfb_ms: Some(10),
            timing: None,
            truncated: false,
            protocol: "HTTP/1.1".into(),
            cookies: vec![],
        }
    }

    #[test]
    fn validates_matching_response_successfully() {
        let spec = parse_openapi(SAMPLE_SPEC).unwrap();
        let resp = make_resp(
            200,
            "application/json; charset=utf-8",
            r#"{"id": 42, "email": "ada@example.com", "role": "admin"}"#,
        );
        let report = validate_response_against_spec(
            &spec,
            HttpMethod::Get,
            "https://api.example.com/v1/users/42",
            &resp,
        );
        assert!(report.passed, "expected pass, got: {:?}", report.checks);
        assert_eq!(report.matched_operation.as_deref(), Some("GET /users/{id}"));
    }

    #[test]
    fn reports_missing_required_field_and_enum_mismatch() {
        let spec = parse_openapi(SAMPLE_SPEC).unwrap();
        let resp = make_resp(200, "application/json", r#"{"id": "oops", "role": "guest"}"#);
        let report = validate_response_against_spec(
            &spec,
            HttpMethod::Get,
            "https://api.example.com/v1/users/42",
            &resp,
        );
        assert!(!report.passed);
        let msgs: Vec<&str> = report.checks.iter().map(|c| c.message.as_str()).collect();
        assert!(msgs.iter().any(|m| m.contains("body.email: missing required field")));
        assert!(msgs.iter().any(|m| m.contains("body.id: expected integer, got string")));
        assert!(msgs.iter().any(|m| m.contains("body.role: value `guest` is not in allowed enum")));
    }

    #[test]
    fn reports_undocumented_status_and_wrong_content_type() {
        let spec = parse_openapi(SAMPLE_SPEC).unwrap();
        let resp_404 = make_resp(404, "application/json", r#"{}"#);
        let r1 = validate_response_against_spec(
            &spec,
            HttpMethod::Get,
            "https://api.example.com/v1/users/42",
            &resp_404,
        );
        assert!(!r1.passed);

        let resp_html = make_resp(200, "text/html", "<html></html>");
        let r2 = validate_response_against_spec(
            &spec,
            HttpMethod::Get,
            "https://api.example.com/v1/users/42",
            &resp_html,
        );
        assert!(!r2.passed);
    }
}
