//! JUnit XML report formatting for test suites and workflows.

use std::fmt::Write as _;

use crate::model::ExecutionResult;
use crate::workflow::{StepOutcome, WorkflowRunResult};

/// Formats a slice of request `ExecutionResult`s into a JUnit XML `<testsuites>` document.
pub fn format_test_results_junit(suite_name: &str, results: &[ExecutionResult]) -> String {
    let total = results.len();
    let mut failures = 0usize;
    let mut errors = 0usize;
    let mut total_ms = 0u64;

    for r in results {
        total_ms += r.duration_ms;
        if r.error.is_some() {
            errors += 1;
        } else if !r.all_assertions_passed() {
            failures += 1;
        }
    }

    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<testsuites>\n");
    let _ = writeln!(
        out,
        "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"{}\" skipped=\"0\" time=\"{:.3}\">",
        escape_xml_attr(suite_name),
        total,
        failures,
        errors,
        ms_to_secs(total_ms),
    );

    for r in results {
        let classname = r.request_id.as_deref().unwrap_or("xmres");
        let name = format!("{} {}", r.method, r.request_name);
        write_execution_testcase(&mut out, classname, &name, r, None);
    }

    out.push_str("  </testsuite>\n");
    out.push_str("</testsuites>\n");
    out
}

/// Formats a `WorkflowRunResult` into a JUnit XML `<testsuites>` document.
pub fn format_workflow_result_junit(run: &WorkflowRunResult) -> String {
    let total = run.steps.len();
    let mut failures = 0usize;
    let mut errors = 0usize;
    let mut skipped = 0usize;

    for step in &run.steps {
        match step.outcome {
            StepOutcome::Passed => {}
            StepOutcome::Skipped => skipped += 1,
            StepOutcome::Failed => {
                if step
                    .execution
                    .as_ref()
                    .and_then(|e| e.error.as_ref())
                    .is_some()
                    || step.execution.is_none()
                {
                    errors += 1;
                } else {
                    failures += 1;
                }
            }
        }
    }

    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<testsuites>\n");
    let _ = writeln!(
        out,
        "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"{}\" skipped=\"{}\" time=\"{:.3}\">",
        escape_xml_attr(&run.workflow_id),
        total,
        failures,
        errors,
        skipped,
        ms_to_secs(run.duration_ms),
    );

    for step in &run.steps {
        let classname = format!("workflow.{}", run.workflow_id);
        let name = format!("[{}] {}", step.step_index + 1, step.step_name);
        match step.outcome {
            StepOutcome::Skipped => {
                let _ = writeln!(
                    out,
                    "    <testcase name=\"{}\" classname=\"{}\" time=\"0.000\">",
                    escape_xml_attr(&name),
                    escape_xml_attr(&classname),
                );
                let reason = step.skip_reason.as_deref().unwrap_or("Skipped");
                let _ = writeln!(
                    out,
                    "      <skipped message=\"{}\"/>",
                    escape_xml_attr(reason)
                );
                out.push_str("    </testcase>\n");
            }
            StepOutcome::Passed | StepOutcome::Failed => {
                if let Some(exec) = &step.execution {
                    write_execution_testcase(&mut out, &classname, &name, exec, None);
                } else {
                    let _ = writeln!(
                        out,
                        "    <testcase name=\"{}\" classname=\"{}\" time=\"0.000\">",
                        escape_xml_attr(&name),
                        escape_xml_attr(&classname),
                    );
                    out.push_str("      <error message=\"Step failed without execution result\" type=\"WorkflowError\"/>\n");
                    out.push_str("    </testcase>\n");
                }
            }
        }
    }

    out.push_str("  </testsuite>\n");
    out.push_str("</testsuites>\n");
    out
}

fn write_execution_testcase(
    out: &mut String,
    classname: &str,
    name: &str,
    exec: &ExecutionResult,
    extra_failure: Option<&str>,
) {
    let time_s = ms_to_secs(exec.duration_ms);
    let failed_assertions: Vec<_> = exec.assertions.iter().filter(|a| !a.passed).collect();

    if exec.error.is_none() && failed_assertions.is_empty() && extra_failure.is_none() {
        let _ = writeln!(
            out,
            "    <testcase name=\"{}\" classname=\"{}\" time=\"{:.3}\"/>",
            escape_xml_attr(name),
            escape_xml_attr(classname),
            time_s,
        );
        return;
    }

    let _ = writeln!(
        out,
        "    <testcase name=\"{}\" classname=\"{}\" time=\"{:.3}\">",
        escape_xml_attr(name),
        escape_xml_attr(classname),
        time_s,
    );

    if let Some(err) = &exec.error {
        let _ = writeln!(
            out,
            "      <error message=\"{}\" type=\"RequestError\">{}</error>",
            escape_xml_attr(err),
            escape_xml_text(&format!("URL: {}\nError: {}", exec.resolved_url, err)),
        );
    } else {
        let mut messages = Vec::new();
        for a in &failed_assertions {
            messages.push(format!("{} -> {}", a.expression, a.message));
        }
        if let Some(extra) = extra_failure {
            messages.push(extra.to_string());
        }
        let summary = messages
            .first()
            .cloned()
            .unwrap_or_else(|| "Assertion failed".to_string());
        let _ = writeln!(
            out,
            "      <failure message=\"{}\" type=\"AssertionError\">{}</failure>",
            escape_xml_attr(&summary),
            escape_xml_text(&messages.join("\n")),
        );
    }

    out.push_str("    </testcase>\n");
}

fn ms_to_secs(ms: u64) -> f64 {
    ms as f64 / 1000.0
}

fn escape_xml_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
    out
}

fn escape_xml_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AssertionResult, HttpMethod};
    use crate::workflow::WorkflowStepResult;
    use chrono::Utc;
    use std::collections::BTreeMap;
    use uuid::Uuid;

    fn sample_exec(name: &str, error: Option<&str>, assertions: Vec<AssertionResult>) -> ExecutionResult {
        ExecutionResult {
            id: Uuid::new_v4(),
            timestamp: Utc::now(),
            request_id: Some("users.list".into()),
            request_name: name.into(),
            method: HttpMethod::Get,
            resolved_url: "https://api.example.com/users?a=1&b=2".into(),
            response: None,
            error: error.map(str::to_string),
            assertions,
            duration_ms: 125,
        }
    }

    #[test]
    fn formats_test_results_with_pass_fail_and_error() {
        let pass = sample_exec(
            "List <Users>",
            None,
            vec![AssertionResult {
                expression: "status == 200".into(),
                passed: true,
                message: "ok".into(),
            }],
        );
        let fail = sample_exec(
            "Create \"User\"",
            None,
            vec![AssertionResult {
                expression: "status == 201".into(),
                passed: false,
                message: "expected 201, got 400".into(),
            }],
        );
        let err = sample_exec("Broken", Some("connection refused & timeout"), vec![]);

        let xml = format_test_results_junit("smoke", &[pass, fail, err]);
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("testsuite name=\"smoke\" tests=\"3\" failures=\"1\" errors=\"1\" skipped=\"0\" time=\"0.375\""));
        assert!(xml.contains("List &lt;Users&gt;"));
        assert!(xml.contains("Create &quot;User&quot;"));
        assert!(xml.contains("<failure message=\"status == 201 -&gt; expected 201, got 400\""));
        assert!(xml.contains("<error message=\"connection refused &amp; timeout\""));
    }

    #[test]
    fn formats_workflow_with_skipped_step() {
        let run = WorkflowRunResult {
            workflow_id: "auth-flow".into(),
            workflow_name: "Auth Flow".into(),
            steps: vec![
                WorkflowStepResult {
                    step_index: 0,
                    step_name: "Login".into(),
                    request_target: "auth.login".into(),
                    outcome: StepOutcome::Passed,
                    skip_reason: None,
                    extracted: BTreeMap::new(),
                    execution: Some(sample_exec("Login", None, vec![])),
                },
                WorkflowStepResult {
                    step_index: 1,
                    step_name: "Optional".into(),
                    request_target: "auth.me".into(),
                    outcome: StepOutcome::Skipped,
                    skip_reason: Some("condition `status == 201` was false".into()),
                    extracted: BTreeMap::new(),
                    execution: None,
                },
            ],
            extracted_variables: BTreeMap::new(),
            passed: 1,
            failed: 0,
            skipped: 1,
            duration_ms: 250,
        };

        let xml = format_workflow_result_junit(&run);
        assert!(xml.contains("tests=\"2\" failures=\"0\" errors=\"0\" skipped=\"1\" time=\"0.250\""));
        assert!(xml.contains("<skipped message=\"condition `status == 201` was false\"/>"));
    }
}
