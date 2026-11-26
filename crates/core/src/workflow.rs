use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{ExecutionResult, RetryPolicy};

/// Sequential multi-request workflow stored under `.xmres/workflows/<id>.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    #[serde(default)]
    pub stop_on_failure: Option<bool>,
    #[serde(default)]
    pub steps: Vec<WorkflowStep>,
}

impl Workflow {
    pub fn should_stop_on_failure(&self) -> bool {
        self.stop_on_failure.unwrap_or(true)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowStep {
    #[serde(default)]
    pub name: Option<String>,
    /// Target request identifier (`request_id` or `collection_id.request_id`).
    pub request: String,
    /// Optional condition evaluated against the previous executed step's response (e.g. `status == 200`).
    #[serde(default)]
    pub when: Option<String>,
    /// Step-scoped variable overrides.
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    /// Response extractors (`var_name: "$.token"`) merged with `RequestSpec.extract`.
    #[serde(default)]
    pub extract: BTreeMap<String, String>,
    /// Extra assertion expressions merged with `RequestSpec.tests`.
    #[serde(default)]
    pub tests: Vec<String>,
    #[serde(default)]
    pub continue_on_failure: bool,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub retry: Option<RetryPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    Passed,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowStepResult {
    pub step_index: usize,
    pub step_name: String,
    pub request_target: String,
    pub outcome: StepOutcome,
    #[serde(default)]
    pub skip_reason: Option<String>,
    #[serde(default)]
    pub extracted: BTreeMap<String, String>,
    #[serde(default)]
    pub execution: Option<ExecutionResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRunResult {
    pub workflow_id: String,
    pub workflow_name: String,
    pub steps: Vec<WorkflowStepResult>,
    pub extracted_variables: BTreeMap<String, String>,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub duration_ms: u64,
}

impl WorkflowRunResult {
    pub fn is_success(&self) -> bool {
        self.failed == 0
    }
}
