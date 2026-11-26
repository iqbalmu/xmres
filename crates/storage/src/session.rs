use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use xmres_core::RequestSpec;

use crate::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedTabState {
    pub root: PathBuf,
    #[serde(default)]
    pub active_env: Option<String>,
    #[serde(default)]
    pub selected_request_id: Option<String>,
    #[serde(default)]
    pub draft_request: Option<RequestSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SavedSession {
    #[serde(default)]
    pub tabs: Vec<SavedTabState>,
    #[serde(default)]
    pub active_tab_idx: usize,
    #[serde(default = "default_true")]
    pub show_sidebar: bool,
    #[serde(default)]
    pub scratchpad_request: Option<RequestSpec>,
    #[serde(default)]
    pub sidebar_pct: Option<u16>,
    #[serde(default)]
    pub request_pct: Option<u16>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    file_path: PathBuf,
}

impl SessionStore {
    pub fn default_location() -> Self {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(std::env::temp_dir);
        Self {
            file_path: base.join("xmres").join("session.json"),
        }
    }

    pub fn with_path(file_path: impl Into<PathBuf>) -> Self {
        Self {
            file_path: file_path.into(),
        }
    }

    pub fn load(&self) -> Option<SavedSession> {
        let raw = fs::read_to_string(&self.file_path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save(&self, session: &SavedSession) -> Result<()> {
        if let Some(parent) = self.file_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(session).unwrap_or_else(|_| "{}".to_string());
        fs::write(&self.file_path, json)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrips_saved_session() {
        let dir = tempdir().unwrap();
        let store = SessionStore::with_path(dir.path().join("session.json"));

        let session = SavedSession {
            tabs: vec![SavedTabState {
                root: PathBuf::from("/tmp/demo"),
                active_env: Some("local".into()),
                selected_request_id: Some("posts.list".into()),
                draft_request: None,
            }],
            active_tab_idx: 0,
            show_sidebar: true,
            scratchpad_request: None,
            sidebar_pct: Some(30),
            request_pct: Some(50),
        };
        store.save(&session).unwrap();

        let loaded = store.load().unwrap();
        assert_eq!(loaded.sidebar_pct, Some(30));
        assert_eq!(loaded.request_pct, Some(50));
        assert_eq!(loaded.tabs.len(), 1);
        assert_eq!(loaded.tabs[0].active_env.as_deref(), Some("local"));
        assert_eq!(
            loaded.tabs[0].selected_request_id.as_deref(),
            Some("posts.list")
        );
    }
}
