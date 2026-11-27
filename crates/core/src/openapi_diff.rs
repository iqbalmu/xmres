//! Semantic OpenAPI 3.0 / 3.1 API diff engine (`breaking`, `non-breaking`, `unknown`).

use std::collections::{BTreeMap, HashSet};

use openapiv3::{
    OpenAPI, Operation, Parameter, PathItem, ReferenceOr, RequestBody, Response, Schema,
    SchemaKind, StatusCode, Type,
};
use serde::{Deserialize, Serialize};

use crate::model::HttpMethod;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeSeverity {
    Breaking,
    NonBreaking,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiChange {
    pub severity: ChangeSeverity,
    pub operation: String,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiDiffReport {
    pub old_version: String,
    pub new_version: String,
    pub changes: Vec<ApiChange>,
    pub breaking_count: usize,
    pub non_breaking_count: usize,
    pub unknown_count: usize,
}

/// Compares two parsed OpenAPI specifications and classifies changes.
pub fn diff_openapi(old: &OpenAPI, new: &OpenAPI) -> ApiDiffReport {
    let mut changes = Vec::new();

    let old_ops = collect_operations(old);
    let new_ops = collect_operations(new);

    for (key, old_op) in &old_ops {
        let op_label = format!("{} {}", key.1, key.0);
        match new_ops.get(key) {
            None => {
                changes.push(ApiChange {
                    severity: ChangeSeverity::Breaking,
                    operation: op_label,
                    path: "operation".into(),
                    message: "endpoint removed".into(),
                });
            }
            Some(new_op) => {
                diff_operation(old, new, &op_label, old_op, new_op, &mut changes);
            }
        }
    }

    for key in new_ops.keys() {
        if !old_ops.contains_key(key) {
            let op_label = format!("{} {}", key.1, key.0);
            changes.push(ApiChange {
                severity: ChangeSeverity::NonBreaking,
                operation: op_label,
                path: "operation".into(),
                message: "endpoint added".into(),
            });
        }
    }

    let breaking_count = changes
        .iter()
        .filter(|c| c.severity == ChangeSeverity::Breaking)
        .count();
    let non_breaking_count = changes
        .iter()
        .filter(|c| c.severity == ChangeSeverity::NonBreaking)
        .count();
    let unknown_count = changes
        .iter()
        .filter(|c| c.severity == ChangeSeverity::Unknown)
        .count();

    ApiDiffReport {
        old_version: old.info.version.clone(),
        new_version: new.info.version.clone(),
        changes,
        breaking_count,
        non_breaking_count,
        unknown_count,
    }
}

fn collect_operations<'a>(spec: &'a OpenAPI) -> BTreeMap<(String, HttpMethod), &'a Operation> {
    let mut map = BTreeMap::new();
    for (path, item_ref) in &spec.paths.paths {
        let Some(item) = resolve_path_item(spec, item_ref) else {
            continue;
        };
        for (method, op_opt) in [
            (HttpMethod::Get, item.get.as_ref()),
            (HttpMethod::Post, item.post.as_ref()),
            (HttpMethod::Put, item.put.as_ref()),
            (HttpMethod::Patch, item.patch.as_ref()),
            (HttpMethod::Delete, item.delete.as_ref()),
            (HttpMethod::Head, item.head.as_ref()),
            (HttpMethod::Options, item.options.as_ref()),
        ] {
            if let Some(op) = op_opt {
                map.insert((path.clone(), method), op);
            }
        }
    }
    map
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

fn diff_operation(
    old_spec: &OpenAPI,
    new_spec: &OpenAPI,
    op_label: &str,
    old_op: &Operation,
    new_op: &Operation,
    changes: &mut Vec<ApiChange>,
) {
    // Parameters diff
    let old_params = collect_params(old_spec, old_op);
    let new_params = collect_params(new_spec, new_op);

    for (name, old_req) in &old_params {
        match new_params.get(name) {
            None => changes.push(ApiChange {
                severity: if *old_req {
                    ChangeSeverity::Breaking
                } else {
                    ChangeSeverity::Unknown
                },
                operation: op_label.into(),
                path: format!("param.{name}"),
                message: format!("parameter `{name}` removed"),
            }),
            Some(new_req) if !old_req && *new_req => changes.push(ApiChange {
                severity: ChangeSeverity::Breaking,
                operation: op_label.into(),
                path: format!("param.{name}"),
                message: format!("parameter `{name}` changed from optional -> required"),
            }),
            Some(new_req) if *old_req && !new_req => changes.push(ApiChange {
                severity: ChangeSeverity::NonBreaking,
                operation: op_label.into(),
                path: format!("param.{name}"),
                message: format!("parameter `{name}` changed from required -> optional"),
            }),
            Some(_) => {}
        }
    }
    for (name, new_req) in &new_params {
        if !old_params.contains_key(name) {
            changes.push(ApiChange {
                severity: if *new_req {
                    ChangeSeverity::Breaking
                } else {
                    ChangeSeverity::NonBreaking
                },
                operation: op_label.into(),
                path: format!("param.{name}"),
                message: if *new_req {
                    format!("required parameter `{name}` added")
                } else {
                    format!("optional parameter `{name}` added")
                },
            });
        }
    }

    // Request body diff (application/json)
    let old_rb = old_op
        .request_body
        .as_ref()
        .and_then(|r| resolve_request_body(old_spec, r));
    let new_rb = new_op
        .request_body
        .as_ref()
        .and_then(|r| resolve_request_body(new_spec, r));
    if let (Some(orb), Some(nrb)) = (old_rb, new_rb) {
        if !orb.required && nrb.required {
            changes.push(ApiChange {
                severity: ChangeSeverity::Breaking,
                operation: op_label.into(),
                path: "requestBody".into(),
                message: "request body changed from optional -> required".into(),
            });
        }
        if let (Some(om), Some(nm)) = (
            orb.content.get("application/json"),
            nrb.content.get("application/json"),
        ) && let (Some(os), Some(ns)) = (&om.schema, &nm.schema)
        {
            let mut visited = HashSet::new();
            diff_schema(
                old_spec,
                new_spec,
                op_label,
                os,
                ns,
                "requestBody",
                SchemaDirection::Request,
                &mut visited,
                changes,
            );
        }
    } else if old_rb.is_none() && new_rb.is_some_and(|r| r.required) {
        changes.push(ApiChange {
            severity: ChangeSeverity::Breaking,
            operation: op_label.into(),
            path: "requestBody".into(),
            message: "required request body added".into(),
        });
    }

    // Response 200 / 201 / 2xx schema diff
    for code in [StatusCode::Code(200), StatusCode::Code(201), StatusCode::Range(2)] {
        let old_resp = old_op
            .responses
            .responses
            .get(&code)
            .and_then(|r| resolve_response(old_spec, r));
        let new_resp = new_op
            .responses
            .responses
            .get(&code)
            .and_then(|r| resolve_response(new_spec, r));
        if let (Some(or), Some(nr)) = (old_resp, new_resp)
            && let (Some(om), Some(nm)) = (
                or.content.get("application/json"),
                nr.content.get("application/json"),
            )
            && let (Some(os), Some(ns)) = (&om.schema, &nm.schema)
        {
            let mut visited = HashSet::new();
            diff_schema(
                old_spec,
                new_spec,
                op_label,
                os,
                ns,
                &format!("response.{code}"),
                SchemaDirection::Response,
                &mut visited,
                changes,
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SchemaDirection {
    Request,
    Response,
}

#[allow(clippy::too_many_arguments)]
fn diff_schema(
    old_spec: &OpenAPI,
    new_spec: &OpenAPI,
    op_label: &str,
    old_ref: &ReferenceOr<Schema>,
    new_ref: &ReferenceOr<Schema>,
    path: &str,
    dir: SchemaDirection,
    visited: &mut HashSet<String>,
    changes: &mut Vec<ApiChange>,
) {
    if visited.contains(path) {
        return;
    }
    visited.insert(path.to_string());

    let Some(old_s) = resolve_schema(old_spec, old_ref) else {
        return;
    };
    let Some(new_s) = resolve_schema(new_spec, new_ref) else {
        return;
    };

    match (&old_s.schema_kind, &new_s.schema_kind) {
        (SchemaKind::Type(Type::Object(oo)), SchemaKind::Type(Type::Object(no))) => {
            let old_req: HashSet<&str> = oo.required.iter().map(String::as_str).collect();
            let new_req: HashSet<&str> = no.required.iter().map(String::as_str).collect();

            for (prop, o_prop_ref) in &oo.properties {
                let prop_path = format!("{path}.{prop}");
                match no.properties.get(prop) {
                    None => {
                        changes.push(ApiChange {
                            severity: if dir == SchemaDirection::Response {
                                ChangeSeverity::Breaking
                            } else {
                                ChangeSeverity::Unknown
                            },
                            operation: op_label.into(),
                            path: prop_path,
                            message: format!("field `{prop}` removed"),
                        });
                    }
                    Some(n_prop_ref) => {
                        let was_req = old_req.contains(prop.as_str());
                        let is_req = new_req.contains(prop.as_str());
                        if !was_req && is_req && dir == SchemaDirection::Request {
                            changes.push(ApiChange {
                                severity: ChangeSeverity::Breaking,
                                operation: op_label.into(),
                                path: prop_path.clone(),
                                message: format!("field `{prop}` changed from optional -> required"),
                            });
                        }
                        let o_unboxed = unbox_schema(o_prop_ref);
                        let n_unboxed = unbox_schema(n_prop_ref);
                        diff_schema(
                            old_spec,
                            new_spec,
                            op_label,
                            &o_unboxed,
                            &n_unboxed,
                            &prop_path,
                            dir,
                            visited,
                            changes,
                        );
                    }
                }
            }

            for prop in no.properties.keys() {
                if !oo.properties.contains_key(prop) {
                    let is_req = new_req.contains(prop.as_str());
                    let sev = if dir == SchemaDirection::Request && is_req {
                        ChangeSeverity::Breaking
                    } else {
                        ChangeSeverity::NonBreaking
                    };
                    changes.push(ApiChange {
                        severity: sev,
                        operation: op_label.into(),
                        path: format!("{path}.{prop}"),
                        message: format!("field `{prop}` added"),
                    });
                }
            }
        }
        (SchemaKind::Type(Type::Array(oa)), SchemaKind::Type(Type::Array(na))) => {
            if let (Some(oi), Some(ni)) = (&oa.items, &na.items) {
                diff_schema(
                    old_spec,
                    new_spec,
                    op_label,
                    &unbox_schema(oi),
                    &unbox_schema(ni),
                    &format!("{path}[]"),
                    dir,
                    visited,
                    changes,
                );
            }
        }
        (SchemaKind::Type(ot), SchemaKind::Type(nt)) => {
            if schema_type_tag(ot) != schema_type_tag(nt) {
                changes.push(ApiChange {
                    severity: ChangeSeverity::Breaking,
                    operation: op_label.into(),
                    path: path.into(),
                    message: format!(
                        "type changed from {} -> {}",
                        schema_type_tag(ot),
                        schema_type_tag(nt)
                    ),
                });
            }
        }
        _ => {
            if old_s.schema_kind != new_s.schema_kind {
                changes.push(ApiChange {
                    severity: ChangeSeverity::Unknown,
                    operation: op_label.into(),
                    path: path.into(),
                    message: "schema structure changed".into(),
                });
            }
        }
    }
}

fn schema_type_tag(t: &Type) -> &'static str {
    match t {
        Type::String(_) => "string",
        Type::Number(_) => "number",
        Type::Integer(_) => "integer",
        Type::Object(_) => "object",
        Type::Array(_) => "array",
        Type::Boolean(_) => "boolean",
    }
}

fn unbox_schema(r: &ReferenceOr<Box<Schema>>) -> ReferenceOr<Schema> {
    match r {
        ReferenceOr::Item(b) => ReferenceOr::Item(b.as_ref().clone()),
        ReferenceOr::Reference { reference } => ReferenceOr::Reference {
            reference: reference.clone(),
        },
    }
}

fn collect_params(spec: &OpenAPI, op: &Operation) -> BTreeMap<String, bool> {
    let mut map = BTreeMap::new();
    for p_ref in &op.parameters {
        if let Some(p) = resolve_param(spec, p_ref) {
            let data = match p {
                Parameter::Query { parameter_data, .. }
                | Parameter::Header { parameter_data, .. }
                | Parameter::Path { parameter_data, .. }
                | Parameter::Cookie { parameter_data, .. } => parameter_data,
            };
            map.insert(data.name.clone(), data.required);
        }
    }
    map
}

fn resolve_param<'a>(
    spec: &'a OpenAPI,
    p_ref: &'a ReferenceOr<Parameter>,
) -> Option<&'a Parameter> {
    match p_ref {
        ReferenceOr::Item(p) => Some(p),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/parameters/")?;
            match spec.components.as_ref()?.parameters.get(name)? {
                ReferenceOr::Item(p) => Some(p),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn resolve_request_body<'a>(
    spec: &'a OpenAPI,
    rb_ref: &'a ReferenceOr<RequestBody>,
) -> Option<&'a RequestBody> {
    match rb_ref {
        ReferenceOr::Item(rb) => Some(rb),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/requestBodies/")?;
            match spec.components.as_ref()?.request_bodies.get(name)? {
                ReferenceOr::Item(rb) => Some(rb),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn resolve_response<'a>(
    spec: &'a OpenAPI,
    r_ref: &'a ReferenceOr<Response>,
) -> Option<&'a Response> {
    match r_ref {
        ReferenceOr::Item(r) => Some(r),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/responses/")?;
            match spec.components.as_ref()?.responses.get(name)? {
                ReferenceOr::Item(r) => Some(r),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn resolve_schema<'a>(spec: &'a OpenAPI, s_ref: &'a ReferenceOr<Schema>) -> Option<&'a Schema> {
    match s_ref {
        ReferenceOr::Item(s) => Some(s),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/schemas/")?;
            match spec.components.as_ref()?.schemas.get(name)? {
                ReferenceOr::Item(s) => Some(s),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openapi::parse_openapi;

    #[test]
    fn detects_breaking_and_non_breaking_changes() {
        let old_yaml = r##"
openapi: "3.0.3"
info:
  title: API
  version: "1.0.0"
paths:
  /users/{id}:
    get:
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema:
                type: object
                properties:
                  id: { type: integer }
                  email: { type: string }
  /users:
    post:
      requestBody:
        required: true
        content:
          application/json:
            schema:
              type: object
              properties:
                name: { type: string }
      responses:
        "201":
          description: created
"##;

        let new_yaml = r##"
openapi: "3.0.3"
info:
  title: API
  version: "2.0.0"
paths:
  /users/{id}:
    get:
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema:
                type: object
                properties:
                  id: { type: integer }
                  avatar: { type: string }
  /users:
    post:
      requestBody:
        required: true
        content:
          application/json:
            schema:
              type: object
              required: [name]
              properties:
                name: { type: string }
      responses:
        "201":
          description: created
  /users/{id}/orders:
    get:
      responses:
        "200":
          description: ok
"##;

        let old = parse_openapi(old_yaml).unwrap();
        let new = parse_openapi(new_yaml).unwrap();
        let report = diff_openapi(&old, &new);

        assert_eq!(report.old_version, "1.0.0");
        assert_eq!(report.new_version, "2.0.0");
        assert!(report.breaking_count >= 2);
        assert!(report.non_breaking_count >= 2);
        assert!(report.changes.iter().any(|c| {
            c.severity == ChangeSeverity::Breaking && c.message.contains("email")
        }));
        assert!(report.changes.iter().any(|c| {
            c.severity == ChangeSeverity::Breaking && c.message.contains("optional -> required")
        }));
        assert!(report.changes.iter().any(|c| {
            c.severity == ChangeSeverity::NonBreaking && c.operation.contains("/users/{id}/orders")
        }));
    }
}
