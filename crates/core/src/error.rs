use thiserror::Error;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("validation error: {0}")]
    Validation(String),

    #[error("variable resolution error: {0}")]
    VariableResolution(String),

    #[error("assertion parse error: {0}")]
    AssertionParse(String),

    #[error("openapi import error: {0}")]
    OpenApiImport(String),

    #[error("serialization error: {0}")]
    Serialization(String),
}
