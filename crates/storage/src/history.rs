use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use xmres_core::{AssertionResult, ExecutionResult};
use xmres_secrets::{mask_headers, mask_secrets};

use crate::Result;

const MAX_BODY_PREVIEW_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub request_id: Option<String>,
    pub request_name: String,
    pub method: String,
    pub resolved_url: String,
    pub status: Option<u16>,
    pub duration_ms: u64,
    pub size_bytes: usize,
    pub error: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body_preview: String,
    pub assertions: Vec<AssertionResult>,
}

pub struct HistoryStore {
    conn: Connection,
}

impl HistoryStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS executions (
                id TEXT PRIMARY KEY,
                timestamp TEXT NOT NULL,
                request_id TEXT,
                request_name TEXT NOT NULL,
                method TEXT NOT NULL,
                resolved_url TEXT NOT NULL,
                status INTEGER,
                duration_ms INTEGER NOT NULL,
                size_bytes INTEGER NOT NULL,
                error TEXT,
                headers_json TEXT NOT NULL,
                body_preview TEXT NOT NULL,
                assertions_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_executions_ts ON executions(timestamp DESC);
            CREATE INDEX IF NOT EXISTS idx_executions_req ON executions(request_id);",
        )?;
        Ok(Self { conn })
    }

    pub fn record(&self, result: &ExecutionResult, secret_values: &[&str]) -> Result<()> {
        let masked_url = mask_secrets(&result.resolved_url, secret_values);
        let masked_error = result
            .error
            .as_deref()
            .map(|e| mask_secrets(e, secret_values));

        let (status, size_bytes, headers, body_preview) = match &result.response {
            Some(resp) => {
                let masked_hdrs = mask_headers(&resp.headers, secret_values);
                let text = resp.body_text();
                let truncated = if text.len() > MAX_BODY_PREVIEW_BYTES {
                    let mut end = MAX_BODY_PREVIEW_BYTES;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    &text[..end]
                } else {
                    text.as_ref()
                };
                let masked_body = mask_secrets(truncated, secret_values);
                (
                    Some(i64::from(resp.status)),
                    resp.size_bytes as i64,
                    masked_hdrs,
                    masked_body,
                )
            }
            None => (None, 0, Vec::new(), String::new()),
        };

        let headers_json = serde_json::to_string(&headers).unwrap_or_else(|_| "[]".into());
        let assertions_json =
            serde_json::to_string(&result.assertions).unwrap_or_else(|_| "[]".into());

        self.conn.execute(
            "INSERT OR REPLACE INTO executions (
                id, timestamp, request_id, request_name, method, resolved_url,
                status, duration_ms, size_bytes, error, headers_json, body_preview, assertions_json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                result.id.to_string(),
                result.timestamp.to_rfc3339(),
                result.request_id,
                result.request_name,
                result.method.as_str(),
                masked_url,
                status,
                result.duration_ms as i64,
                size_bytes,
                masked_error,
                headers_json,
                body_preview,
                assertions_json,
            ],
        )?;
        Ok(())
    }

    pub fn list_recent(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, timestamp, request_id, request_name, method, resolved_url,
                    status, duration_ms, size_bytes, error, headers_json, body_preview, assertions_json
             FROM executions
             ORDER BY timestamp DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], row_to_entry)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<HistoryEntry>> {
        let like = format!("%{query}%");
        let mut stmt = self.conn.prepare(
            "SELECT id, timestamp, request_id, request_name, method, resolved_url,
                    status, duration_ms, size_bytes, error, headers_json, body_preview, assertions_json
             FROM executions
             WHERE resolved_url LIKE ?1 OR request_name LIKE ?1 OR method LIKE ?1
             ORDER BY timestamp DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![like, limit as i64], row_to_entry)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
}

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    let ts_raw: String = row.get(1)?;
    let timestamp = DateTime::parse_from_rfc3339(&ts_raw)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now());
    let status: Option<i64> = row.get(6)?;
    let duration_ms: i64 = row.get(7)?;
    let size_bytes: i64 = row.get(8)?;
    let headers_json: String = row.get(10)?;
    let assertions_json: String = row.get(12)?;

    Ok(HistoryEntry {
        id: row.get(0)?,
        timestamp,
        request_id: row.get(2)?,
        request_name: row.get(3)?,
        method: row.get(4)?,
        resolved_url: row.get(5)?,
        status: status.and_then(|s| u16::try_from(s).ok()),
        duration_ms: duration_ms.max(0) as u64,
        size_bytes: size_bytes.max(0) as usize,
        error: row.get(9)?,
        headers: serde_json::from_str(&headers_json).unwrap_or_default(),
        body_preview: row.get(11)?,
        assertions: serde_json::from_str(&assertions_json).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use uuid::Uuid;
    use xmres_core::{HttpMethod, ResponseData};

    #[test]
    fn records_and_masks_secrets_in_sqlite_history() {
        let dir = tempdir().unwrap();
        let db = HistoryStore::open(&dir.path().join("history.db")).unwrap();

        let res = ExecutionResult {
            id: Uuid::new_v4(),
            timestamp: Utc::now(),
            request_id: Some("users.list".into()),
            request_name: "List Users".into(),
            method: HttpMethod::Get,
            resolved_url: "https://api.example.com/users?key=my-secret-token".into(),
            response: Some(ResponseData {
                status: 200,
                status_text: "OK".into(),
                headers: vec![("Authorization".into(), "Bearer my-secret-token".into())],
                body: b"{\"echo\":\"my-secret-token\"}".to_vec(),
                size_bytes: 26,
                duration_ms: 42,
                protocol: "HTTP/1.1".into(),
                cookies: vec![],
            }),
            error: None,
            assertions: vec![],
            duration_ms: 42,
        };

        db.record(&res, &["my-secret-token"]).unwrap();

        let items = db.list_recent(10).unwrap();
        assert_eq!(items.len(), 1);
        assert!(!items[0].resolved_url.contains("my-secret-token"));
        assert!(items[0].resolved_url.contains("***"));
        assert_eq!(items[0].headers[0].1, "***");
        assert!(!items[0].body_preview.contains("my-secret-token"));

        let searched = db.search("users", 10).unwrap();
        assert_eq!(searched.len(), 1);
    }
}
