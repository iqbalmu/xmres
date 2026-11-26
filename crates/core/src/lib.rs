//! Core domain models, variable resolution, assertion engine, extractors, workflows, cURL & OpenAPI import for `xmres`.

pub mod curl;
pub mod curl_import;
pub mod error;
pub mod extract;
pub mod model;
pub mod openapi;
pub mod request;
pub mod testing;
pub mod variables;
pub mod workflow;

pub use error::{CoreError, Result};
pub use model::{
    ApiKeyLocation, AssertionResult, AuthConfig, Collection, Environment, ExecutionResult,
    HttpMethod, HttpOptions, KeyValue, MultipartField, ProjectConfig, RequestBody, RequestSpec,
    ResponseData, RetryBackoff, RetryPolicy, SecretRef, SecretSource, format_bytes,
};
pub use variables::VariableContext;
pub use workflow::{StepOutcome, Workflow, WorkflowRunResult, WorkflowStep, WorkflowStepResult};
