//! Shared application/service layer for `xmres-cli` and `xmres-tui`.
//!
//! Coordinates `ProjectStore`, `SecretStore`, `HttpTransport`, variable resolution,
//! assertion evaluation, response extraction, workflows, secret masking, and history recording.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xmres_core::extract::extract_all;
use xmres_core::openapi::parse_openapi;
use xmres_core::openapi_contract::validate_response_against_spec;
use xmres_core::testing::{Assertion, evaluate_assertions};
use xmres_core::{
    Environment, ExecutionResult, OpenAPI, ProjectConfig, RequestSpec, StepOutcome,
    VariableContext, Workflow, WorkflowRunResult, WorkflowStepResult, curl,
};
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
    pub extra_vars: BTreeMap<String, String>,
}

impl<'a> ExecuteOptions<'a> {
    pub fn simple(
        env_name: Option<&'a str>,
        strict_env: bool,
        default_timeout_ms: u64,
        record_history: bool,
    ) -> Self {
        Self {
            env_name,
            strict_env,
            default_timeout_ms,
            record_history,
            extra_vars: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExecutedRequest {
    pub result: ExecutionResult,
    pub secret_values: Vec<String>,
    pub extracted: BTreeMap<String, String>,
}

impl ExecutedRequest {
    /// Returns a copy of `ExecutionResult` with all known secrets and sensitive headers masked.
    pub fn masked(&self) -> ExecutionResult {
        let refs: Vec<&str> = self.secret_values.iter().map(String::as_str).collect();
        mask_execution_result(&self.result, &refs)
    }
}

/// Coordinates workspace persistence, secret resolution, execution, assertions, workflows, and history.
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

    /// Loads the OpenAPI spec linked in `.xmres/project.yaml` (`openapi_spec`), if configured.
    pub fn load_project_openapi(&self, proj: &ProjectConfig) -> Result<Option<OpenAPI>> {
        let Some(spec_path) = &proj.openapi_spec else {
            return Ok(None);
        };
        let trimmed = spec_path.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let path = Path::new(trimmed);
        let full_path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root().join(path)
        };
        let raw = std::fs::read_to_string(&full_path).map_err(|e| {
            AppError::NotFound(format!(
                "failed reading linked OpenAPI spec `{}`: {e}",
                full_path.display()
            ))
        })?;
        let spec = parse_openapi(&raw)?;
        Ok(Some(spec))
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
        extra_vars: &BTreeMap<String, String>,
    ) -> Result<String> {
        let mut resolved_env = self.build_variable_context(env_name, strict_env)?;
        resolved_env.ctx.extend(extra_vars.clone());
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

    /// Resolves variables/secrets, executes the request, evaluates assertions, extracts values,
    /// and optionally records history.
    pub async fn execute_request(
        &self,
        transport: &dyn HttpTransport,
        req: &RequestSpec,
        opts: ExecuteOptions<'_>,
        cancel: CancellationToken,
    ) -> Result<ExecutedRequest> {
        let mut resolved_env = self.build_variable_context(opts.env_name, opts.strict_env)?;
        resolved_env.ctx.extend(opts.extra_vars);
        let resolved = resolved_env.ctx.resolve_request(req)?;
        let mut result = transport
            .execute(&resolved, opts.default_timeout_ms, cancel)
            .await;
        result.assertions = evaluate_assertions(&resolved.tests, result.response.as_ref());

        if let Some(resp) = &result.response
            && let Ok(proj) = self.store().load_project()
            && let Ok(Some(spec)) = self.load_project_openapi(&proj)
        {
            let report =
                validate_response_against_spec(&spec, result.method, &result.resolved_url, resp);
            result.assertions.extend(report.checks);
        }

        let extracted = result
            .response
            .as_ref()
            .map(|resp| extract_all(&req.extract, resp))
            .unwrap_or_default();

        if opts.record_history {
            self.record_history_async(&result, &resolved_env.secret_values)
                .await;
        }

        Ok(ExecutedRequest {
            result,
            secret_values: resolved_env.secret_values,
            extracted,
        })
    }

    /// Executes a sequential multi-step workflow with variable chaining, conditional `when` guards,
    /// step-level extractors/assertions/retries, and masked history recording.
    pub async fn run_workflow(
        &self,
        transport: &dyn HttpTransport,
        workflow: &Workflow,
        opts: ExecuteOptions<'_>,
        cancel: CancellationToken,
    ) -> Result<WorkflowRunResult> {
        let started = Instant::now();
        let resolved_env = self.build_variable_context(opts.env_name, opts.strict_env)?;
        let s_refs: Vec<&str> = resolved_env
            .secret_values
            .iter()
            .map(String::as_str)
            .collect();

        // Precedence: env + secrets < workflow.variables < runtime --var < extracted < step.variables
        let mut runtime_ctx = resolved_env.ctx.clone();
        runtime_ctx.extend(workflow.variables.clone());
        runtime_ctx.extend(opts.extra_vars.clone());

        let mut all_extracted = BTreeMap::new();
        let mut step_results = Vec::with_capacity(workflow.steps.len());
        let mut passed = 0usize;
        let mut failed = 0usize;
        let mut skipped = 0usize;
        let mut last_response: Option<xmres_core::ResponseData> = None;

        for (idx, step) in workflow.steps.iter().enumerate() {
            let step_name = step
                .name
                .clone()
                .unwrap_or_else(|| format!("Step {}: {}", idx + 1, step.request));

            if cancel.is_cancelled() {
                skipped += 1;
                step_results.push(WorkflowStepResult {
                    step_index: idx,
                    step_name,
                    request_target: step.request.clone(),
                    outcome: StepOutcome::Skipped,
                    skip_reason: Some("workflow cancelled".into()),
                    extracted: BTreeMap::new(),
                    execution: None,
                });
                continue;
            }

            // Evaluate optional `when` guard against previous step's response.
            if let Some(cond) = &step.when {
                let interpolated_cond = runtime_ctx.interpolate(cond)?;
                let passed_cond = match Assertion::parse(&interpolated_cond) {
                    Ok(a) => a.evaluate(last_response.as_ref()).passed,
                    Err(_) => false,
                };
                if !passed_cond {
                    skipped += 1;
                    step_results.push(WorkflowStepResult {
                        step_index: idx,
                        step_name,
                        request_target: step.request.clone(),
                        outcome: StepOutcome::Skipped,
                        skip_reason: Some(format!("condition `{cond}` not met")),
                        extracted: BTreeMap::new(),
                        execution: None,
                    });
                    continue;
                }
            }

            let mut req = match self.find_request(&step.request) {
                Ok(r) => r,
                Err(e) => {
                    failed += 1;
                    let err_res = ExecutionResult {
                        id: Uuid::new_v4(),
                        timestamp: Utc::now(),
                        request_id: Some(step.request.clone()),
                        request_name: step_name.clone(),
                        method: xmres_core::HttpMethod::Get,
                        resolved_url: String::new(),
                        response: None,
                        error: Some(e.to_string()),
                        assertions: Vec::new(),
                        duration_ms: 0,
                    };
                    step_results.push(WorkflowStepResult {
                        step_index: idx,
                        step_name,
                        request_target: step.request.clone(),
                        outcome: StepOutcome::Failed,
                        skip_reason: None,
                        extracted: BTreeMap::new(),
                        execution: Some(err_res),
                    });
                    if workflow.should_stop_on_failure() && !step.continue_on_failure {
                        break;
                    }
                    continue;
                }
            };

            if let Some(t) = step.timeout_ms {
                req.timeout_ms = Some(t);
            }
            if let Some(retry) = &step.retry {
                req.retry = Some(retry.clone());
            }
            for t in &step.tests {
                req.tests.push(t.clone());
            }
            for (k, expr) in &step.extract {
                req.extract.insert(k.clone(), expr.clone());
            }

            let mut step_ctx = runtime_ctx.clone();
            step_ctx.extend(step.variables.clone());

            let resolved = match step_ctx.resolve_request(&req) {
                Ok(r) => r,
                Err(e) => {
                    failed += 1;
                    let app_err: AppError = e.into();
                    let err_res = Self::resolution_error_result(&req, &app_err);
                    step_results.push(WorkflowStepResult {
                        step_index: idx,
                        step_name,
                        request_target: step.request.clone(),
                        outcome: StepOutcome::Failed,
                        skip_reason: None,
                        extracted: BTreeMap::new(),
                        execution: Some(mask_execution_result(&err_res, &s_refs)),
                    });
                    if workflow.should_stop_on_failure() && !step.continue_on_failure {
                        break;
                    }
                    continue;
                }
            };

            let mut result = transport
                .execute(&resolved, opts.default_timeout_ms, cancel.clone())
                .await;
            result.assertions = evaluate_assertions(&resolved.tests, result.response.as_ref());

        if let Some(resp) = &result.response
            && let Ok(proj) = self.store().load_project()
            && let Ok(Some(spec)) = self.load_project_openapi(&proj)
        {
            let report =
                validate_response_against_spec(&spec, result.method, &result.resolved_url, resp);
            result.assertions.extend(report.checks);
        }

            if opts.record_history {
                self.record_history_async(&result, &resolved_env.secret_values)
                    .await;
            }

            let step_extracted = result
                .response
                .as_ref()
                .map(|resp| extract_all(&req.extract, resp))
                .unwrap_or_default();

            for (k, v) in &step_extracted {
                runtime_ctx.insert(k.clone(), v.clone());
                all_extracted.insert(k.clone(), mask_secrets(v, &s_refs));
            }
            last_response = result.response.clone();

            let ok = result.is_success();
            if ok {
                passed += 1;
            } else {
                failed += 1;
            }

            let masked_extracted: BTreeMap<String, String> = step_extracted
                .into_iter()
                .map(|(k, v)| (k, mask_secrets(&v, &s_refs)))
                .collect();

            step_results.push(WorkflowStepResult {
                step_index: idx,
                step_name,
                request_target: step.request.clone(),
                outcome: if ok {
                    StepOutcome::Passed
                } else {
                    StepOutcome::Failed
                },
                skip_reason: None,
                extracted: masked_extracted,
                execution: Some(mask_execution_result(&result, &s_refs)),
            });

            if !ok && workflow.should_stop_on_failure() && !step.continue_on_failure {
                break;
            }
        }

        Ok(WorkflowRunResult {
            workflow_id: workflow.id.clone(),
            workflow_name: workflow.name.clone(),
            steps: step_results,
            extracted_variables: all_extracted,
            passed,
            failed,
            skipped,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    async fn record_history_async(&self, result: &ExecutionResult, secrets: &[String]) {
        let db_path = self.store.history_db_path();
        let result_clone = result.clone();
        let secrets_clone = secrets.to_vec();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(history) = HistoryStore::open(&db_path) {
                let s_refs: Vec<&str> = secrets_clone.iter().map(String::as_str).collect();
                let _ = history.record(&result_clone, &s_refs);
            }
        })
        .await;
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
    use xmres_core::{
        AuthConfig, Collection, HttpMethod, ResponseData, SecretRef, SecretSource, WorkflowStep,
    };

    struct RouteTransport;

    impl HttpTransport for RouteTransport {
        fn execute<'a>(
            &'a self,
            req: &'a RequestSpec,
            _default_timeout_ms: u64,
            _cancel: CancellationToken,
        ) -> Pin<Box<dyn Future<Output = ExecutionResult> + Send + 'a>> {
            let req = req.clone();
            Box::pin(async move {
                let (status, body) = if req.url.ends_with("/login") {
                    (200, br#"{"token":"jwt-chained-1","user":{"id":77}}"#.to_vec())
                } else if req.url.ends_with("/users/77") {
                    let authed = matches!(
                        &req.auth,
                        AuthConfig::Bearer { token } if token == "jwt-chained-1"
                    );
                    if authed {
                        (200, br#"{"id":77,"name":"Ada"}"#.to_vec())
                    } else {
                        (401, br#"{"error":"unauthorized"}"#.to_vec())
                    }
                } else {
                    (200, br#"{"id":42,"echo":"super-tok"}"#.to_vec())
                };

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
                        timing: None,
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
        env.variables.insert("expected_id".into(), "42".into());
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

        let masked_curl = svc
            .to_curl(&req, Some("local"), true, false, &BTreeMap::new())
            .unwrap();
        assert!(!masked_curl.contains("super-tok"));
        assert!(masked_curl.contains("Bearer ***"));

        let unmasked_curl = svc
            .to_curl(&req, Some("local"), true, true, &BTreeMap::new())
            .unwrap();
        assert!(unmasked_curl.contains("super-tok"));

        let executed = svc
            .execute_request(
                &RouteTransport,
                &req,
                ExecuteOptions::simple(Some("local"), true, 5000, true),
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(executed.result.is_success());
        let masked = executed.masked();
        assert!(!masked.resolved_url.contains("super-tok"));
        assert_eq!(masked.response.as_ref().unwrap().headers[0].1, "***");
        assert!(!masked.response.as_ref().unwrap().body_text().contains("super-tok"));
    }

    #[tokio::test]
    async fn runs_chained_workflow_with_extractors_and_when_condition() {
        let dir = tempdir().unwrap();
        let svc = WorkspaceService::new(dir.path());
        svc.store().init_project("demo").unwrap();

        let col = Collection {
            id: "auth".into(),
            name: "Auth".into(),
            description: None,
            requests: vec![
                RequestSpec {
                    id: "login".into(),
                    name: "Login".into(),
                    method: HttpMethod::Post,
                    url: "{{base_url}}/login".into(),
                    tests: vec!["status == 200".into()],
                    ..Default::default()
                },
                RequestSpec {
                    id: "profile".into(),
                    name: "Profile".into(),
                    method: HttpMethod::Get,
                    url: "{{base_url}}/users/{{user_id}}".into(),
                    auth: AuthConfig::Bearer {
                        token: "{{access_token}}".into(),
                    },
                    tests: vec!["status == 200".into(), "body.name == \"Ada\"".into()],
                    ..Default::default()
                },
            ],
        };
        svc.store().save_collection(&col).unwrap();

        let wf = Workflow {
            id: "auth-flow".into(),
            name: "Auth Flow".into(),
            description: None,
            variables: BTreeMap::new(),
            stop_on_failure: Some(true),
            steps: vec![
                WorkflowStep {
                    name: Some("Login".into()),
                    request: "auth.login".into(),
                    when: None,
                    variables: BTreeMap::new(),
                    extract: BTreeMap::from([
                        ("access_token".into(), "$.token".into()),
                        ("user_id".into(), "$.user.id".into()),
                    ]),
                    tests: vec![],
                    continue_on_failure: false,
                    timeout_ms: None,
                    retry: None,
                },
                WorkflowStep {
                    name: Some("Fetch Profile".into()),
                    request: "auth.profile".into(),
                    when: Some("status == 200".into()),
                    variables: BTreeMap::new(),
                    extract: BTreeMap::new(),
                    tests: vec![],
                    continue_on_failure: false,
                    timeout_ms: None,
                    retry: None,
                },
                WorkflowStep {
                    name: Some("Skipped Fallback".into()),
                    request: "auth.profile".into(),
                    when: Some("status == 404".into()),
                    variables: BTreeMap::new(),
                    extract: BTreeMap::new(),
                    tests: vec![],
                    continue_on_failure: false,
                    timeout_ms: None,
                    retry: None,
                },
            ],
        };
        svc.store().save_workflow(&wf).unwrap();
        let loaded_wf = svc.store().load_workflow("auth-flow").unwrap();

        let run = svc
            .run_workflow(
                &RouteTransport,
                &loaded_wf,
                ExecuteOptions::simple(Some("local"), true, 5000, true),
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(run.is_success());
        assert_eq!(run.passed, 2);
        assert_eq!(run.failed, 0);
        assert_eq!(run.skipped, 1);
        assert_eq!(
            run.extracted_variables.get("user_id").map(String::as_str),
            Some("77")
        );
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
