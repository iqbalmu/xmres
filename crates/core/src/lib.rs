//! Core domain models, variable resolution, assertion engine, and OpenAPI import for `xmres`.

pub mod curl;
pub mod error;
pub mod model;
pub mod variables;

pub use error::{CoreError, Result};
pub use model::{
    ApiKeyLocation, AssertionResult, AuthConfig, Collection, Environment, ExecutionResult,
    HttpMethod, KeyValue, ProjectConfig, RequestBody, RequestSpec, ResponseData, SecretRef,
    SecretSource,
};
pub use variables::VariableContext;
