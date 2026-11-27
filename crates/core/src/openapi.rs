use std::collections::HashSet;

use openapiv3::{
    APIKeyLocation as OApiKeyLocation, OpenAPI, Operation, Parameter, PathItem, ReferenceOr,
    RequestBody as ORequestBody, Schema, SchemaKind, SecurityScheme, Type,
};
use serde_json::{Map, Value, json};

use crate::error::{CoreError, Result};
use crate::model::{
    ApiKeyLocation, AuthConfig, Collection, HttpMethod, KeyValue, MultipartField, RequestBody,
    RequestSpec,
};

/// Parses an OpenAPI 3.0 or 3.1 (YAML or JSON) document into `openapiv3::OpenAPI`.
pub fn parse_openapi(raw: &str) -> Result<OpenAPI> {
    let mut doc_val: Value = serde_yaml_ng::from_str(raw)
        .map_err(|e| CoreError::OpenApiImport(format!("failed to parse YAML/JSON: {e}")))?;

    normalize_openapi_31_if_needed(&mut doc_val);

    serde_json::from_value(doc_val)
        .map_err(|e| CoreError::OpenApiImport(format!("failed to parse OpenAPI spec: {e}")))
}

/// Imports an OpenAPI 3.0 or 3.1 (YAML or JSON) document into an `xmres` `Collection`.
///
/// Resolves `$ref` entries (PathItems, Parameters, RequestBodies, Schemas, SecuritySchemes),
/// merges path-level shared parameters, converts `{param}` templates to `{{param}}`,
/// synthesizes example/schema bodies, detects auth schemes, and deduplicates request IDs.
pub fn import_openapi(raw: &str, collection_id: &str) -> Result<Collection> {
    let spec = parse_openapi(raw)?;

    let base_url = spec
        .servers
        .first()
        .map(|s| s.url.trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "{{base_url}}".to_string());

    let mut requests = Vec::new();
    let mut seen_ids = HashSet::new();

    for (path, item_ref) in &spec.paths.paths {
        let Some(item) = resolve_path_item(&spec, item_ref) else {
            continue;
        };
        collect_path_operations(&spec, path, &base_url, item, &mut requests, &mut seen_ids);
    }

    Ok(Collection {
        id: collection_id.to_string(),
        name: spec.info.title,
        description: spec.info.description,
        requests,
    })
}

/// Normalizes common OpenAPI 3.1 JSON Schema constructs so `openapiv3` can parse 3.1 documents cleanly.
fn normalize_openapi_31_if_needed(doc: &mut Value) {
    let Some(obj) = doc.as_object_mut() else {
        return;
    };
    let is_31 = obj
        .get("openapi")
        .and_then(Value::as_str)
        .is_some_and(|v| v.starts_with("3.1"));
    if !is_31 {
        return;
    }

    obj.insert("openapi".to_string(), Value::String("3.0.3".to_string()));
    obj.remove("jsonSchemaDialect");
    obj.remove("webhooks");
    normalize_schema_types_31(doc);
}

fn normalize_schema_types_31(val: &mut Value) {
    match val {
        Value::Object(map) => {
            if let Some(Value::Array(types)) = map.get("type").cloned() {
                let mut non_null: Vec<String> = Vec::new();
                let mut has_null = false;
                for t in types {
                    if let Some(s) = t.as_str() {
                        if s == "null" {
                            has_null = true;
                        } else {
                            non_null.push(s.to_string());
                        }
                    }
                }
                if let Some(primary) = non_null.into_iter().next() {
                    map.insert("type".to_string(), Value::String(primary));
                    if has_null {
                        map.insert("nullable".to_string(), Value::Bool(true));
                    }
                }
            }
            for v in map.values_mut() {
                normalize_schema_types_31(v);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                normalize_schema_types_31(item);
            }
        }
        _ => {}
    }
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

fn resolve_parameter<'a>(
    spec: &'a OpenAPI,
    param_ref: &'a ReferenceOr<Parameter>,
) -> Option<&'a Parameter> {
    match param_ref {
        ReferenceOr::Item(p) => Some(p),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/parameters/")?;
            let components = spec.components.as_ref()?;
            match components.parameters.get(name)? {
                ReferenceOr::Item(p) => Some(p),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn resolve_request_body<'a>(
    spec: &'a OpenAPI,
    body_ref: &'a ReferenceOr<ORequestBody>,
) -> Option<&'a ORequestBody> {
    match body_ref {
        ReferenceOr::Item(b) => Some(b),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/requestBodies/")?;
            let components = spec.components.as_ref()?;
            match components.request_bodies.get(name)? {
                ReferenceOr::Item(b) => Some(b),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn resolve_schema<'a>(
    spec: &'a OpenAPI,
    schema_ref: &'a ReferenceOr<Schema>,
) -> Option<&'a Schema> {
    match schema_ref {
        ReferenceOr::Item(s) => Some(s),
        ReferenceOr::Reference { reference } => {
            let name = reference.strip_prefix("#/components/schemas/")?;
            let components = spec.components.as_ref()?;
            match components.schemas.get(name)? {
                ReferenceOr::Item(s) => Some(s),
                ReferenceOr::Reference { .. } => None,
            }
        }
    }
}

fn resolve_security_scheme<'a>(
    spec: &'a OpenAPI,
    scheme_name: &str,
) -> Option<&'a SecurityScheme> {
    let components = spec.components.as_ref()?;
    match components.security_schemes.get(scheme_name)? {
        ReferenceOr::Item(s) => Some(s),
        ReferenceOr::Reference { .. } => None,
    }
}

fn collect_path_operations(
    spec: &OpenAPI,
    path: &str,
    base_url: &str,
    item: &PathItem,
    out: &mut Vec<RequestSpec>,
    seen_ids: &mut HashSet<String>,
) {
    let ops: [(HttpMethod, Option<&Operation>); 7] = [
        (HttpMethod::Get, item.get.as_ref()),
        (HttpMethod::Post, item.post.as_ref()),
        (HttpMethod::Put, item.put.as_ref()),
        (HttpMethod::Patch, item.patch.as_ref()),
        (HttpMethod::Delete, item.delete.as_ref()),
        (HttpMethod::Head, item.head.as_ref()),
        (HttpMethod::Options, item.options.as_ref()),
    ];

    let templated_path = convert_path_params(path);

    for (method, op_opt) in ops {
        let Some(op) = op_opt else {
            continue;
        };

        let base_id = op.operation_id.clone().unwrap_or_else(|| {
            let segs: Vec<String> = path
                .trim_matches('/')
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|seg| {
                    if let Some(param) = seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                        format!("by-{param}")
                    } else {
                        seg.to_string()
                    }
                })
                .collect();
            let slug = if segs.is_empty() {
                "root".to_string()
            } else {
                segs.join(".")
            };
            format!("{}.{slug}", method.as_str().to_lowercase())
        });
        let id = deduplicate_id(base_id, seen_ids);

        let name = op
            .summary
            .clone()
            .unwrap_or_else(|| format!("{} {path}", method.as_str()));

        let mut query: Vec<KeyValue> = Vec::new();
        let mut headers: Vec<KeyValue> = vec![KeyValue::new("Accept", "application/json")];

        // Merge path-level shared parameters first, then operation-level overrides.
        let mut merged_params: Vec<&Parameter> = Vec::new();
        for p_ref in &item.parameters {
            if let Some(p) = resolve_parameter(spec, p_ref) {
                merged_params.push(p);
            }
        }
        for p_ref in &op.parameters {
            if let Some(p) = resolve_parameter(spec, p_ref) {
                let name = p.parameter_data_ref().name.as_str();
                merged_params.retain(|existing| existing.parameter_data_ref().name != name);
                merged_params.push(p);
            }
        }

        for param in merged_params {
            match param {
                Parameter::Query { parameter_data, .. } => {
                    let default_val = parameter_data
                        .example
                        .as_ref()
                        .map(value_to_inline_string)
                        .unwrap_or_default();
                    query.push(KeyValue::new(&parameter_data.name, default_val));
                }
                Parameter::Header { parameter_data, .. } => {
                    let default_val = parameter_data
                        .example
                        .as_ref()
                        .map(value_to_inline_string)
                        .unwrap_or_default();
                    headers.push(KeyValue::new(&parameter_data.name, default_val));
                }
                _ => {}
            }
        }

        let auth = detect_auth(spec, op);
        let body = build_request_body(spec, op);

        out.push(RequestSpec {
            id,
            name,
            method,
            url: format!("{base_url}{templated_path}"),
            query,
            headers,
            auth,
            body,
            ..Default::default()
        });
    }
}

fn convert_path_params(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    let chars: Vec<char> = path.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                out.push('{');
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == '}') {
                let param: String = chars[i + 1..i + 1 + end_rel].iter().collect();
                out.push_str("{{");
                out.push_str(param.trim());
                out.push_str("}}");
                i = i + 2 + end_rel;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn deduplicate_id(base: String, seen: &mut HashSet<String>) -> String {
    if seen.insert(base.clone()) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}-{n}");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

fn detect_auth(spec: &OpenAPI, op: &Operation) -> AuthConfig {
    let requirements = op.security.as_ref().or(spec.security.as_ref());
    let Some(reqs) = requirements else {
        return AuthConfig::None;
    };
    for req in reqs {
        for scheme_name in req.keys() {
            let Some(scheme) = resolve_security_scheme(spec, scheme_name) else {
                continue;
            };
            match scheme {
                SecurityScheme::HTTP { scheme, .. } => {
                    if scheme.eq_ignore_ascii_case("bearer") {
                        return AuthConfig::Bearer {
                            token: "{{bearer_token}}".to_string(),
                        };
                    }
                    if scheme.eq_ignore_ascii_case("basic") {
                        return AuthConfig::Basic {
                            username: "{{username}}".to_string(),
                            password: "{{password}}".to_string(),
                        };
                    }
                }
                SecurityScheme::APIKey { location, name, .. } => {
                    let loc = match location {
                        OApiKeyLocation::Query => ApiKeyLocation::Query,
                        _ => ApiKeyLocation::Header,
                    };
                    return AuthConfig::ApiKey {
                        key: name.clone(),
                        value: "{{api_key}}".to_string(),
                        location: loc,
                    };
                }
                SecurityScheme::OAuth2 { .. } | SecurityScheme::OpenIDConnect { .. } => {
                    return AuthConfig::Bearer {
                        token: "{{access_token}}".to_string(),
                    };
                }
            }
        }
    }
    AuthConfig::None
}

fn build_request_body(spec: &OpenAPI, op: &Operation) -> RequestBody {
    let Some(body_ref) = op.request_body.as_ref() else {
        return RequestBody::None;
    };
    let Some(rb) = resolve_request_body(spec, body_ref) else {
        return RequestBody::Json("{}".to_string());
    };

    if let Some(media) = rb.content.get("application/json").or_else(|| {
        rb.content
            .iter()
            .find(|(ct, _)| ct.contains("json"))
            .map(|(_, m)| m)
    }) {
        let sample = media
            .example
            .clone()
            .or_else(|| {
                media.examples.values().find_map(|ex| match ex {
                    ReferenceOr::Item(e) => e.value.clone(),
                    ReferenceOr::Reference { .. } => None,
                })
            })
            .or_else(|| {
                media
                    .schema
                    .as_ref()
                    .and_then(|s| resolve_schema(spec, s))
                    .map(|s| synthesize_schema_example(spec, s, 0))
            })
            .unwrap_or_else(|| json!({}));

        let pretty = serde_json::to_string_pretty(&sample).unwrap_or_else(|_| "{}".to_string());
        return RequestBody::Json(pretty);
    }

    if let Some(media) = rb.content.get("application/x-www-form-urlencoded") {
        let mut items = Vec::new();
        if let Some(schema) = media.schema.as_ref().and_then(|s| resolve_schema(spec, s))
            && let SchemaKind::Type(Type::Object(obj)) = &schema.schema_kind
        {
            for (k, prop_ref) in &obj.properties {
                let sample = match prop_ref {
                    ReferenceOr::Item(s) => {
                        value_to_inline_string(&synthesize_schema_example(spec, s, 1))
                    }
                    ReferenceOr::Reference { reference } => {
                        let ref_schema = ReferenceOr::Reference {
                            reference: reference.clone(),
                        };
                        resolve_schema(spec, &ref_schema)
                            .map(|s| value_to_inline_string(&synthesize_schema_example(spec, s, 1)))
                            .unwrap_or_default()
                    }
                };
                items.push(KeyValue::new(k, sample));
            }
        }
        return RequestBody::FormUrlEncoded(items);
    }

    if let Some(media) = rb.content.get("multipart/form-data") {
        let mut fields = Vec::new();
        if let Some(schema) = media.schema.as_ref().and_then(|s| resolve_schema(spec, s))
            && let SchemaKind::Type(Type::Object(obj)) = &schema.schema_kind
        {
            for (k, prop_ref) in &obj.properties {
                let is_file = match prop_ref {
                    ReferenceOr::Item(s) => is_binary_schema(s),
                    ReferenceOr::Reference { reference } => {
                        let ref_schema = ReferenceOr::Reference {
                            reference: reference.clone(),
                        };
                        resolve_schema(spec, &ref_schema).is_some_and(is_binary_schema)
                    }
                };
                if is_file {
                    fields.push(MultipartField::file(k, "./file.bin"));
                } else {
                    fields.push(MultipartField::text(k, ""));
                }
            }
        }
        return RequestBody::Multipart(fields);
    }

    if let Some((ct, media)) = rb.content.iter().next() {
        let content = media
            .example
            .as_ref()
            .map(value_to_inline_string)
            .unwrap_or_default();
        return RequestBody::Raw {
            content,
            content_type: Some(ct.clone()),
        };
    }

    RequestBody::Json("{}".to_string())
}

fn is_binary_schema(s: &Schema) -> bool {
    matches!(
        &s.schema_kind,
        SchemaKind::Type(Type::String(st))
            if matches!(
                st.format,
                openapiv3::VariantOrUnknownOrEmpty::Item(openapiv3::StringFormat::Binary)
            )
    )
}

fn synthesize_schema_example(spec: &OpenAPI, schema: &Schema, depth: usize) -> Value {
    if depth > 4 {
        return json!({});
    }
    if let Some(ex) = &schema.schema_data.example {
        return ex.clone();
    }
    if let Some(def) = &schema.schema_data.default {
        return def.clone();
    }

    match &schema.schema_kind {
        SchemaKind::Type(Type::Object(obj)) => {
            let mut map = Map::new();
            for (k, prop_ref) in &obj.properties {
                let val = match prop_ref {
                    ReferenceOr::Item(s) => synthesize_schema_example(spec, s, depth + 1),
                    ReferenceOr::Reference { reference } => {
                        let ref_schema = ReferenceOr::Reference {
                            reference: reference.clone(),
                        };
                        resolve_schema(spec, &ref_schema)
                            .map(|s| synthesize_schema_example(spec, s, depth + 1))
                            .unwrap_or(Value::Null)
                    }
                };
                map.insert(k.clone(), val);
            }
            Value::Object(map)
        }
        SchemaKind::Type(Type::Array(arr)) => {
            let item = arr
                .items
                .as_ref()
                .and_then(|item_ref| match item_ref {
                    ReferenceOr::Item(s) => Some(synthesize_schema_example(spec, s, depth + 1)),
                    ReferenceOr::Reference { reference } => {
                        let ref_schema = ReferenceOr::Reference {
                            reference: reference.clone(),
                        };
                        resolve_schema(spec, &ref_schema)
                            .map(|s| synthesize_schema_example(spec, s, depth + 1))
                    }
                })
                .unwrap_or_else(|| json!(""));
            Value::Array(vec![item])
        }
        SchemaKind::Type(Type::String(st)) => {
            if let Some(Some(first)) = st.enumeration.first() {
                Value::String(first.clone())
            } else {
                Value::String("string".to_string())
            }
        }
        SchemaKind::Type(Type::Integer(_)) => json!(0),
        SchemaKind::Type(Type::Number(_)) => json!(0.0),
        SchemaKind::Type(Type::Boolean(_)) => json!(false),
        SchemaKind::AllOf { all_of } => {
            let mut merged = Map::new();
            for sub_ref in all_of {
                if let Some(sub) = resolve_schema(spec, sub_ref)
                    && let Value::Object(m) = synthesize_schema_example(spec, sub, depth + 1)
                {
                    merged.extend(m);
                }
            }
            Value::Object(merged)
        }
        SchemaKind::OneOf { one_of } => one_of
            .first()
            .and_then(|s| resolve_schema(spec, s))
            .map(|s| synthesize_schema_example(spec, s, depth + 1))
            .unwrap_or_else(|| json!({})),
        SchemaKind::AnyOf { any_of } => any_of
            .first()
            .and_then(|s| resolve_schema(spec, s))
            .map(|s| synthesize_schema_example(spec, s, depth + 1))
            .unwrap_or_else(|| json!({})),
        _ => json!({}),
    }
}

fn value_to_inline_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_openapi_3_with_refs_security_schema_body_and_path_templates() {
        let yaml = r#"
openapi: 3.1.0
info:
  title: Users API
  version: 2.0.0
servers:
  - url: https://api.example.com
security:
  - bearerAuth: []
components:
  securitySchemes:
    bearerAuth:
      type: http
      scheme: bearer
  parameters:
    TraceHeader:
      name: X-Trace
      in: header
      schema:
        type: string
  schemas:
    CreateUser:
      type: object
      properties:
        name:
          type: string
          example: Ada
        age:
          type: ["integer", "null"]
paths:
  /users/{id}:
    parameters:
      - $ref: '#/components/parameters/TraceHeader'
    get:
      summary: Get User
      responses:
        '200':
          description: OK
  /users:
    post:
      operationId: users.create
      summary: Create User
      requestBody:
        required: true
        content:
          application/json:
            schema:
              $ref: '#/components/schemas/CreateUser'
      responses:
        '201':
          description: Created
"#;

        let col = import_openapi(yaml, "users-api").unwrap();
        assert_eq!(col.name, "Users API");
        assert_eq!(col.requests.len(), 2);

        let get_req = col.requests.iter().find(|r| r.method == HttpMethod::Get).unwrap();
        assert_eq!(get_req.url, "https://api.example.com/users/{{id}}");
        assert_eq!(get_req.id, "get.users.by-id");
        assert!(get_req.headers.iter().any(|h| h.key == "X-Trace"));
        assert_eq!(
            get_req.auth,
            AuthConfig::Bearer {
                token: "{{bearer_token}}".into()
            }
        );

        let post_req = col.requests.iter().find(|r| r.method == HttpMethod::Post).unwrap();
        let RequestBody::Json(body) = &post_req.body else {
            panic!("expected synthesized JSON body");
        };
        assert!(body.contains("\"name\": \"Ada\""));
        assert!(body.contains("\"age\": 0"));
    }
}
