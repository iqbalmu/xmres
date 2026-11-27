//! Structural JSON & HTTP response comparison engine.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonDiffEntry {
    pub path: String,
    pub kind: DiffKind,
    pub left: Option<String>,
    pub right: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseDiffReport {
    pub status_changed: Option<(Option<u16>, Option<u16>)>,
    pub duration_diff_ms: i64,
    pub size_diff_bytes: isize,
    pub header_diffs: Vec<JsonDiffEntry>,
    pub body_is_json: bool,
    pub body_diffs: Vec<JsonDiffEntry>,
    pub body_text_diff: Option<Vec<String>>,
}

impl ResponseDiffReport {
    pub fn is_identical(&self) -> bool {
        self.status_changed.is_none()
            && self.header_diffs.is_empty()
            && self.body_diffs.is_empty()
            && self.body_text_diff.as_ref().is_none_or(Vec::is_empty)
    }
}

/// Recursively computes structural diffs between two JSON `Value`s.
pub fn diff_json_values(left: &Value, right: &Value) -> Vec<JsonDiffEntry> {
    let mut diffs = Vec::new();
    diff_json_recursive(left, right, "$", &mut diffs);
    diffs
}

fn diff_json_recursive(left: &Value, right: &Value, path: &str, out: &mut Vec<JsonDiffEntry>) {
    if left == right {
        return;
    }

    match (left, right) {
        (Value::Object(lm), Value::Object(rm)) => {
            let mut keys: Vec<&String> = lm.keys().chain(rm.keys()).collect();
            keys.sort();
            keys.dedup();

            for k in keys {
                let child_path = format!("{path}.{k}");
                match (lm.get(k), rm.get(k)) {
                    (Some(lv), Some(rv)) => diff_json_recursive(lv, rv, &child_path, out),
                    (Some(lv), None) => out.push(JsonDiffEntry {
                        path: child_path,
                        kind: DiffKind::Removed,
                        left: Some(compact_value(lv)),
                        right: None,
                    }),
                    (None, Some(rv)) => out.push(JsonDiffEntry {
                        path: child_path,
                        kind: DiffKind::Added,
                        left: None,
                        right: Some(compact_value(rv)),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(la), Value::Array(ra)) => {
            let max_len = la.len().max(ra.len());
            for i in 0..max_len {
                let child_path = format!("{path}[{i}]");
                match (la.get(i), ra.get(i)) {
                    (Some(lv), Some(rv)) => diff_json_recursive(lv, rv, &child_path, out),
                    (Some(lv), None) => out.push(JsonDiffEntry {
                        path: child_path,
                        kind: DiffKind::Removed,
                        left: Some(compact_value(lv)),
                        right: None,
                    }),
                    (None, Some(rv)) => out.push(JsonDiffEntry {
                        path: child_path,
                        kind: DiffKind::Added,
                        left: None,
                        right: Some(compact_value(rv)),
                    }),
                    (None, None) => {}
                }
            }
        }
        _ => {
            out.push(JsonDiffEntry {
                path: path.to_string(),
                kind: DiffKind::Changed,
                left: Some(compact_value(left)),
                right: Some(compact_value(right)),
            });
        }
    }
}

fn compact_value(val: &Value) -> String {
    match val {
        Value::String(s) => format!("\"{s}\""),
        other => other.to_string(),
    }
}

/// Compares two HTTP responses (status, duration, size, headers, and structural JSON or text body).
#[allow(clippy::too_many_arguments)]
pub fn compare_responses(
    left_status: Option<u16>,
    left_duration_ms: u64,
    left_size: usize,
    left_headers: &[(String, String)],
    left_body: &[u8],
    right_status: Option<u16>,
    right_duration_ms: u64,
    right_size: usize,
    right_headers: &[(String, String)],
    right_body: &[u8],
) -> ResponseDiffReport {
    let status_changed = if left_status != right_status {
        Some((left_status, right_status))
    } else {
        None
    };

    let duration_diff_ms = right_duration_ms as i64 - left_duration_ms as i64;
    let size_diff_bytes = right_size as isize - left_size as isize;

    let lh: BTreeMap<String, String> = left_headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .collect();
    let rh: BTreeMap<String, String> = right_headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .collect();

    let mut header_keys: Vec<&String> = lh.keys().chain(rh.keys()).collect();
    header_keys.sort();
    header_keys.dedup();
    let mut header_diffs = Vec::new();
    for k in header_keys {
        match (lh.get(k), rh.get(k)) {
            (Some(lv), Some(rv)) if lv != rv => header_diffs.push(JsonDiffEntry {
                path: k.clone(),
                kind: DiffKind::Changed,
                left: Some(lv.clone()),
                right: Some(rv.clone()),
            }),
            (Some(lv), None) => header_diffs.push(JsonDiffEntry {
                path: k.clone(),
                kind: DiffKind::Removed,
                left: Some(lv.clone()),
                right: None,
            }),
            (None, Some(rv)) => header_diffs.push(JsonDiffEntry {
                path: k.clone(),
                kind: DiffKind::Added,
                left: None,
                right: Some(rv.clone()),
            }),
            _ => {}
        }
    }

    if let (Ok(lj), Ok(rj)) = (
        serde_json::from_slice::<Value>(left_body),
        serde_json::from_slice::<Value>(right_body),
    ) {
        let body_diffs = diff_json_values(&lj, &rj);
        ResponseDiffReport {
            status_changed,
            duration_diff_ms,
            size_diff_bytes,
            header_diffs,
            body_is_json: true,
            body_diffs,
            body_text_diff: None,
        }
    } else {
        let lt = String::from_utf8_lossy(left_body);
        let rt = String::from_utf8_lossy(right_body);
        let mut text_diffs = Vec::new();
        if lt != rt {
            let l_lines: Vec<&str> = lt.lines().collect();
            let r_lines: Vec<&str> = rt.lines().collect();
            let max_l = l_lines.len().max(r_lines.len());
            for i in 0..max_l {
                match (l_lines.get(i), r_lines.get(i)) {
                    (Some(a), Some(b)) if a != b => {
                        text_diffs.push(format!("- L{}: {a}", i + 1));
                        text_diffs.push(format!("+ L{}: {b}", i + 1));
                    }
                    (Some(a), None) => text_diffs.push(format!("- L{}: {a}", i + 1)),
                    (None, Some(b)) => text_diffs.push(format!("+ L{}: {b}", i + 1)),
                    _ => {}
                }
            }
        }
        ResponseDiffReport {
            status_changed,
            duration_diff_ms,
            size_diff_bytes,
            header_diffs,
            body_is_json: false,
            body_diffs: Vec::new(),
            body_text_diff: Some(text_diffs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_structural_json_diff() {
        let left = br#"{"id":1,"name":"Ada","tags":["a","b"],"old":true}"#;
        let right = br#"{"id":1,"name":"Grace","tags":["a","b","c"],"role":"admin"}"#;
        let report = compare_responses(
            Some(200),
            100,
            left.len(),
            &[("content-type".into(), "application/json".into())],
            left,
            Some(201),
            125,
            right.len(),
            &[("content-type".into(), "application/json".into())],
            right,
        );

        assert_eq!(report.status_changed, Some((Some(200), Some(201))));
        assert_eq!(report.duration_diff_ms, 25);
        assert!(report.body_is_json);
        assert!(report.body_diffs.iter().any(|d| d.path == "$.name" && d.kind == DiffKind::Changed));
        assert!(report.body_diffs.iter().any(|d| d.path == "$.old" && d.kind == DiffKind::Removed));
        assert!(report.body_diffs.iter().any(|d| d.path == "$.role" && d.kind == DiffKind::Added));
        assert!(report.body_diffs.iter().any(|d| d.path == "$.tags[2]" && d.kind == DiffKind::Added));
    }
}
