use openapiv3::{OpenAPI, Operation, Parameter, PathItem, ReferenceOr};

use crate::error::{CoreError, Result};
use crate::model::{Collection, HttpMethod, KeyValue, RequestBody, RequestSpec};

/// Imports an OpenAPI 3.0 (YAML or JSON) document into an `xmres` `Collection`.
pub fn import_openapi(raw: &str, collection_id: &str) -> Result<Collection> {
    let spec: OpenAPI = serde_yaml_ng::from_str(raw)
        .map_err(|e| CoreError::OpenApiImport(format!("failed to parse OpenAPI 3.0 spec: {e}")))?;

    let base_url = spec
        .servers
        .first()
        .map(|s| s.url.trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "{{base_url}}".to_string());

    let mut requests = Vec::new();

    for (path, item_ref) in &spec.paths.paths {
        let ReferenceOr::Item(item) = item_ref else {
            continue;
        };
        collect_path_operations(path, &base_url, item, &mut requests);
    }

    Ok(Collection {
        id: collection_id.to_string(),
        name: spec.info.title,
        description: spec.info.description,
        requests,
    })
}

fn collect_path_operations(
    path: &str,
    base_url: &str,
    item: &PathItem,
    out: &mut Vec<RequestSpec>,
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

    for (method, op_opt) in ops {
        let Some(op) = op_opt else {
            continue;
        };
        let id = op.operation_id.clone().unwrap_or_else(|| {
            let slug = path
                .trim_matches('/')
                .replace('/', ".")
                .replace(['{', '}'], "");
            format!("{}.{}", method.as_str().to_lowercase(), slug)
        });
        let name = op
            .summary
            .clone()
            .unwrap_or_else(|| format!("{} {path}", method.as_str()));

        let mut query = Vec::new();
        let mut headers = vec![KeyValue::new("Accept", "application/json")];

        for param_ref in &op.parameters {
            let ReferenceOr::Item(param) = param_ref else {
                continue;
            };
            match param {
                Parameter::Query { parameter_data, .. } => {
                    query.push(KeyValue::new(&parameter_data.name, ""));
                }
                Parameter::Header { parameter_data, .. } => {
                    headers.push(KeyValue::new(&parameter_data.name, ""));
                }
                _ => {}
            }
        }

        let body = if op.request_body.is_some() {
            RequestBody::Json("{}".to_string())
        } else {
            RequestBody::None
        };

        out.push(RequestSpec {
            id,
            name,
            method,
            url: format!("{base_url}{path}"),
            query,
            headers,
            body,
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_openapi_3_yaml_into_collection() {
        let yaml = r#"
openapi: 3.0.3
info:
  title: Users API
  version: 1.0.0
servers:
  - url: https://api.example.com
paths:
  /users:
    get:
      operationId: users.list
      summary: List Users
      parameters:
        - name: page
          in: query
          schema:
            type: integer
      responses:
        '200':
          description: OK
    post:
      operationId: users.create
      summary: Create User
      requestBody:
        required: true
        content:
          application/json:
            schema:
              type: object
      responses:
        '201':
          description: Created
"#;

        let col = import_openapi(yaml, "users-api").unwrap();
        assert_eq!(col.name, "Users API");
        assert_eq!(col.requests.len(), 2);
        assert_eq!(col.requests[0].id, "users.list");
        assert_eq!(col.requests[0].method, HttpMethod::Get);
        assert_eq!(col.requests[0].query[0].key, "page");
        assert_eq!(col.requests[1].id, "users.create");
        assert_eq!(col.requests[1].method, HttpMethod::Post);
        assert_eq!(col.requests[1].body, RequestBody::Json("{}".into()));
    }
}
