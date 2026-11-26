//! Core domain models, variable resolution, assertion engine, and OpenAPI import for `xmres`.

pub mod curl;
pub mod error;
pub mod model;
pub mod openapi;
pub mod request;
pub mod testing;
pub mod variables;

pub use error::{CoreError, Result};
pub use model::{
    ApiKeyLocation, AssertionResult, AuthConfig, Collection, Environment, ExecutionResult,
    HttpMethod, KeyValue, ProjectConfig, RequestBody, RequestSpec, ResponseData, SecretRef,
    SecretSource, format_bytes,
};
pub use variables::VariableContext;
