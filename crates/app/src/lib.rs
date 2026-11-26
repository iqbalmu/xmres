//! Shared application/service layer for `xmres-cli` and `xmres-tui`.
//!
//! Coordinates `ProjectStore`, `SecretStore`, `HttpTransport`, variable resolution,
//! assertion evaluation, secret masking, and history recording in one place.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xmres_core::testing::evaluate_assertions;
use xmres_core::{Environment, ExecutionResult, RequestSpec, VariableContext, curl};
use xmres_http_client::HttpTransport;
use xmres_secrets::{CompositeSecretStore, SecretStore, mask_execution_result, mask_secrets};
use xmres_storage::{ProjectStore, history::HistoryStore};

pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Core(#[from] xmres_core::CoreError),

    #[error(transparent)]
    Storage(#[from] xmres_storage::StorageError),

    #[error(transparent)]
    Secret(#[from] xmres_secrets::SecretError),

    #[error("{0}")]
    NotFound(String),
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedEnvContext {
    pub ctx: VariableContext,
    pub secret_values: Vec<String>,
    pub missing_secrets: Vec<String>,
    pub env_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExecuteOptions<'a> {
    pub env_name: Option<&'a str>,
    pub strict_env: bool,
    pub default_timeout_ms: u64,
    pub record_history: bool,
}

#[derive(Debug, Clone)]
pub struct ExecutedRequest {
    pub result: ExecutionResult,
    pub secret_values: Vec<String>,
}

impl ExecutedRequest {
    /// Returns a copy of `ExecutionResult` with all known secrets and sensitive headers masked.
    pub fn masked(&self) -> ExecutionResult {
        let refs: Vec<&str> = self.secret_values.iter().map(String::as_str).collect();
        mask_execution_result(&self.result, &refs)
    }
}

/// Coordinates workspace persistence, secret resolution, execution, assertions, and history.
pub struct WorkspaceService {
    store: ProjectStore,
    secrets: Arc<dyn SecretStore>,
}

impl WorkspaceService {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let store = ProjectStore::new(root);
        let secrets = Arc::new(CompositeSecretStore::new(store.xmres_dir()));
        Self { store, secrets }
    }

    pub fn with_secret_store(root: impl Into<PathBuf>, secrets: Arc<dyn SecretStore>) -> Self {
        let store = ProjectStore::new(root);
        Self { store, secrets }
    }

    pub fn store(&self) -> &ProjectStore {
        &self.store
    }

    pub fn secrets(&self) -> &dyn SecretStore {
        self.secrets.as_ref()
    }

    pub fn root(&self) -> &Path {
        self.store.root()
    }

    /// Builds a `VariableContext` from an environment's variables and resolved secrets.
    ///
    /// When `strict_env` is `true`, requesting an environment that does not exist returns an error.
    pub fn build_variable_context(
        &self,
        env_name: Option<&str>,
        strict_env: bool,
    ) -> Result<ResolvedEnvContext> {
        let mut out = ResolvedEnvContext {
            env_name: env_name.map(ToString::to_string),
            ..Default::default()
        };

        let Some(name) = env_name else {
            return Ok(out);
        };

        let env = match self.store.load_environment(name) {
            Ok(env) => env,
            Err(e) if strict_env => return Err(e.into()),
            Err(_) => return Ok(out),
        };

        out.ctx.extend(env.variables);
        for (k, sref) in &env.secrets {
            match self.secrets.resolve(&env.name, k, sref) {
                Ok(Some(val)) => {
                    out.secret_values.push(val.clone());
                    out.ctx.insert(k.clone(), val);
                }
                Ok(None) => {
                    out.missing_secrets.push(k.clone());
                }
                Err(e) => {
                    if strict_env {
                        return Err(e.into());
                    }
                    out.missing_secrets.push(k.clone());
                }
            }
        }

        Ok(out)
    }

    /// Renders a request as a `curl` command, masking secrets and auth by default.
    pub fn to_curl(
        &self,
        req: &RequestSpec,
        env_name: Option<&str>,
        strict_env: bool,
        show_secrets: bool,
    ) -> Result<String> {
        let resolved_env = self.build_variable_context(env_name, strict_env)?;
        let resolved = resolved_env.ctx.resolve_request(req)?;
        if show_secrets {
            Ok(curl::to_curl(&resolved))
        } else {
            let s_refs: Vec<&str> = resolved_env
                .secret_values
                .iter()
                .map(String::as_str)
                .collect();
            Ok(curl::to_curl_redacted(&resolved, |s| {
                mask_secrets(s, &s_refs)
            }))
        }
    }

    /// Resolves variables/secrets, executes the request, evaluates assertions, and optionally records history.
    pub async fn execute_request(
        &self,
        transport: &dyn HttpTransport,
        req: &RequestSpec,
        opts: ExecuteOptions<'_>,
        cancel: CancellationToken,
    ) -> Result<ExecutedRequest> {
        let resolved_env = self.build_variable_context(opts.env_name, opts.strict_env)?;
        let resolved = resolved_env.ctx.resolve_request(req)?;
        let mut result = transport
            .execute(&resolved, opts.default_timeout_ms, cancel)
            .await;
        result.assertions = evaluate_assertions(&resolved.tests, result.response.as_ref());

        if opts.record_history {
            let db_path = self.store.history_db_path();
            let result_clone = result.clone();
            let secrets_clone = resolved_env.secret_values.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(history) = HistoryStore::open(&db_path) {
                    let s_refs: Vec<&str> = secrets_clone.iter().map(String::as_str).collect();
                    let _ = history.record(&result_clone, &s_refs);
                }
            })
            .await;
        }

        Ok(ExecutedRequest {
            result,
            secret_values: resolved_env.secret_values,
        })
    }

    /// Builds a failed `ExecutionResult` when pre-flight resolution fails (useful in batch test runs).
    pub fn resolution_error_result(req: &RequestSpec, err: &AppError) -> ExecutionResult {
        ExecutionResult {
            id: Uuid::new_v4(),
            timestamp: Utc::now(),
            request_id: Some(req.id.clone()),
            request_name: req.name.clone(),
            method: req.method,
            resolved_url: req.url.clone(),
            response: None,
            error: Some(err.to_string()),
            assertions: Vec::new(),
            duration_ms: 0,
        }
    }

    /// Looks up a request by `request_id` or `collection_id.request_id`.
    pub fn find_request(&self, target: &str) -> Result<RequestSpec> {
        let cols = self.store.list_collections()?;
        for col in cols {
            for req in col.requests {
                if req.id == target || format!("{}.{}", col.id, req.id) == target {
                    return Ok(req);
                }
            }
        }
        Err(AppError::NotFound(format!(
            "request `{target}` not found in any collection"
        )))
    }

    /// Atomically coordinates environment rename across both YAML storage and `.secrets.local`.
    pub fn rename_environment(&self, old_name: &str, new_name: &str) -> Result<Environment> {
        let renamed = self.store.rename_environment(old_name, new_name)?;
        self.secrets.rename_env(old_name, &renamed.name)?;
        Ok(renamed)
    }

    /// Atomically coordinates environment deletion across both YAML storage and `.secrets.local`.
    pub fn delete_environment(&self, name: &str) -> Result<()> {
        self.store.delete_environment(name)?;
        self.secrets.delete_env(name)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::Pin;
    use tempfile::tempdir;
    use xmres_core::{AuthConfig, HttpMethod, ResponseData, SecretRef, SecretSource};

    struct MockTransport {
        status: u16,
        body: Vec<u8>,
    }

    impl HttpTransport for MockTransport {
        fn execute<'a>(
            &'a self,
            req: &'a RequestSpec,
            _default_timeout_ms: u64,
            _cancel: CancellationToken,
        ) -> Pin<Box<dyn Future<Output = ExecutionResult> + Send + 'a>> {
            let req = req.clone();
            let status = self.status;
            let body = self.body.clone();
            Box::pin(async move {
                ExecutionResult {
                    id: Uuid::new_v4(),
                    timestamp: Utc::now(),
                    request_id: Some(req.id),
                    request_name: req.name,
                    method: req.method,
                    resolved_url: req.url,
                    response: Some(ResponseData {
                        status,
                        status_text: "OK".into(),
                        headers: vec![("Authorization".into(), "Bearer super-tok".into())],
                        body: body.clone(),
                        size_bytes: body.len(),
                        duration_ms: 12,
                        ttfb_ms: Some(5),
                        truncated: false,
                        protocol: "HTTP/1.1".into(),
                        cookies: vec![],
                    }),
                    error: None,
                    assertions: Vec::new(),
                    duration_ms: 12,
                }
            })
        }
    }

    #[tokio::test]
    async fn executes_request_masks_curl_and_records_history() {
        let dir = tempdir().unwrap();
        let svc = WorkspaceService::new(dir.path());
        svc.store().init_project("demo").unwrap();

        let mut env = svc.store().load_environment("local").unwrap();
        env.variables
            .insert("expected_id".into(), "42".into());
        env.secrets.insert(
            "api_token".into(),
            SecretRef {
                source: SecretSource::File,
                key: None,
            },
        );
        svc.store().save_environment(&env).unwrap();
        svc.secrets()
            .set_local("local", "api_token", "super-tok")
            .unwrap();

        let req = RequestSpec {
            id: "users.get".into(),
            name: "Get User".into(),
            method: HttpMethod::Get,
            url: "{{base_url}}/users?token={{api_token}}".into(),
            auth: AuthConfig::Bearer {
                token: "{{api_token}}".into(),
            },
            tests: vec![
                "status == 200".into(),
                "body.id == {{expected_id}}".into(),
            ],
            ..Default::default()
        };

        let masked_curl = svc.to_curl(&req, Some("local"), true, false).unwrap();
        assert!(!masked_curl.contains("super-tok"));
        assert!(masked_curl.contains("Bearer ***"));

        let unmasked_curl = svc.to_curl(&req, Some("local"), true, true).unwrap();
        assert!(unmasked_curl.contains("super-tok"));

        let transport = MockTransport {
            status: 200,
            body: br#"{"id":42,"echo":"super-tok"}"#.to_vec(),
        };
        let executed = svc
            .execute_request(
                &transport,
                &req,
                ExecuteOptions {
                    env_name: Some("local"),
                    strict_env: true,
                    default_timeout_ms: 5000,
                    record_history: true,
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(executed.result.is_success());
        let masked = executed.masked();
        assert!(!masked.resolved_url.contains("super-tok"));
        assert_eq!(masked.response.as_ref().unwrap().headers[0].1, "***");
        assert!(!masked.response.as_ref().unwrap().body_text().contains("super-tok"));

        let history = HistoryStore::open(&svc.store().history_db_path()).unwrap();
        let entries = history.list_recent(5).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(!entries[0].resolved_url.contains("super-tok"));
    }

    #[test]
    fn errors_when_strict_env_does_not_exist() {
        let dir = tempdir().unwrap();
        let svc = WorkspaceService::new(dir.path());
        svc.store().init_project("demo").unwrap();

        let err = svc.build_variable_context(Some("nonexistent"), true);
        assert!(err.is_err());
    }
}
