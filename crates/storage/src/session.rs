use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use xmres_core::{AuthConfig, RequestSpec};
use xmres_secrets::is_sensitive_header;

use crate::Result;
use crate::fs_util::{atomic_write, config_dir};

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
    #[serde(default)]
    pub theme: Option<String>,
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
        Self {
            file_path: config_dir().join("session.json"),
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
        let mut sanitized = session.clone();
        for tab in &mut sanitized.tabs {
            if let Some(req) = &mut tab.draft_request {
                sanitize_request_for_session(req);
            }
        }
        if let Some(req) = &mut sanitized.scratchpad_request {
            sanitize_request_for_session(req);
        }

        let json = serde_json::to_string_pretty(&sanitized).unwrap_or_else(|_| "{}".to_string());
        atomic_write(&self.file_path, json.as_bytes(), true)?;
        Ok(())
    }
}

/// Strips literal inline credentials (keeping `{{var}}` template placeholders) before writing session state to disk.
fn sanitize_request_for_session(req: &mut RequestSpec) {
    match &mut req.auth {
        AuthConfig::None => {}
        AuthConfig::Bearer { token } => {
            if !token.is_empty() && !contains_template_var(token) {
                token.clear();
            }
        }
        AuthConfig::Basic { password, .. } => {
            if !password.is_empty() && !contains_template_var(password) {
                password.clear();
            }
        }
        AuthConfig::ApiKey { value, .. } => {
            if !value.is_empty() && !contains_template_var(value) {
                value.clear();
            }
        }
        AuthConfig::OAuth2 {
            client_secret,
            refresh_token,
            access_token,
            ..
        } => {
            if !client_secret.is_empty() && !contains_template_var(client_secret) {
                client_secret.clear();
            }
            if let Some(rt) = refresh_token
                && !rt.is_empty()
                && !contains_template_var(rt)
            {
                *refresh_token = None;
            }
            if let Some(at) = access_token
                && !at.is_empty()
                && !contains_template_var(at)
            {
                *access_token = None;
            }
        }
    }

    for h in &mut req.headers {
        if is_sensitive_header(&h.key) && !h.value.is_empty() && !contains_template_var(&h.value) {
            h.value.clear();
        }
    }
}

fn contains_template_var(s: &str) -> bool {
    s.contains("{{") && s.contains("}}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use xmres_core::KeyValue;

    #[test]
    fn roundtrips_saved_session_and_redacts_inline_secrets() {
        let dir = tempdir().unwrap();
        let store = SessionStore::with_path(dir.path().join("session.json"));

        let draft = RequestSpec {
            auth: AuthConfig::Bearer {
                token: "raw-inline-token".into(),
            },
            headers: vec![
                KeyValue::new("Authorization", "Bearer inline"),
                KeyValue::new("X-Api-Key", "{{api_key}}"),
            ],
            ..Default::default()
        };

        let session = SavedSession {
            tabs: vec![SavedTabState {
                root: PathBuf::from("/tmp/demo"),
                active_env: Some("local".into()),
                selected_request_id: Some("posts.list".into()),
                draft_request: Some(draft),
            }],
            active_tab_idx: 0,
            show_sidebar: true,
            scratchpad_request: None,
            sidebar_pct: Some(30),
            request_pct: Some(50),
            theme: Some("light".into()),
        };
        store.save(&session).unwrap();

        let loaded = store.load().unwrap();
        assert_eq!(loaded.sidebar_pct, Some(30));
        assert_eq!(loaded.request_pct, Some(50));
        assert_eq!(loaded.theme.as_deref(), Some("light"));
        let draft = loaded.tabs[0].draft_request.as_ref().unwrap();
        assert_eq!(draft.auth, AuthConfig::Bearer { token: String::new() });
        assert_eq!(draft.headers[0].value, "");
        assert_eq!(draft.headers[1].value, "{{api_key}}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.path().join("session.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
