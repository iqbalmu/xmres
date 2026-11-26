use std::path::PathBuf;

use xmres_core::{
    AuthConfig, Collection, Environment, ExecutionResult, KeyValue, ProjectConfig, RequestBody,
    RequestSpec,
};
use xmres_storage::recent::RecentProject;

use crate::text_edit::TextBuffer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    Collections,
    Request,
    Response,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Insert,
    CommandPalette,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestTab {
    Body,
    Headers,
    Query,
    Auth,
    Tests,
}

impl RequestTab {
    pub const ALL: [RequestTab; 5] = [
        RequestTab::Body,
        RequestTab::Headers,
        RequestTab::Query,
        RequestTab::Auth,
        RequestTab::Tests,
    ];

    pub fn title(self) -> &'static str {
        match self {
            RequestTab::Body => "Body",
            RequestTab::Headers => "Headers",
            RequestTab::Query => "Query",
            RequestTab::Auth => "Auth",
            RequestTab::Tests => "Tests",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseTab {
    Body,
    Headers,
    Tests,
    Curl,
}

impl ResponseTab {
    pub const ALL: [ResponseTab; 4] = [
        ResponseTab::Body,
        ResponseTab::Headers,
        ResponseTab::Tests,
        ResponseTab::Curl,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ResponseTab::Body => "Body",
            ResponseTab::Headers => "Headers",
            ResponseTab::Tests => "Tests",
            ResponseTab::Curl => "cURL",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestField {
    Url,
    BodyOrTabText,
}

#[derive(Debug, Clone)]
pub struct CollectionEntry {
    pub collection_idx: usize,
    pub request_idx: usize,
    pub collection_name: String,
    pub request: RequestSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteAction {
    OpenProject,
    SendRequest,
    CancelRequest,
    NewRequest,
    SaveRequest,
    RenameRequest,
    DeleteRequest,
    CycleEnvironment,
    OpenExternalEditor,
    ShowCurl,
    ShowHelp,
    Quit,
}

impl PaletteAction {
    pub const ALL: [(PaletteAction, &'static str); 12] = [
        (PaletteAction::OpenProject, "Open / Init Project (o)"),
        (PaletteAction::SendRequest, "Send Request (r)"),
        (
            PaletteAction::CancelRequest,
            "Cancel In-Flight Request (Esc)",
        ),
        (PaletteAction::NewRequest, "New Request (n)"),
        (PaletteAction::SaveRequest, "Save Request (s / Ctrl+S)"),
        (PaletteAction::RenameRequest, "Rename Selected Request (R)"),
        (PaletteAction::DeleteRequest, "Delete Selected Request (d)"),
        (PaletteAction::CycleEnvironment, "Switch Environment (E)"),
        (
            PaletteAction::OpenExternalEditor,
            "Edit Body in $EDITOR (e)",
        ),
        (PaletteAction::ShowCurl, "View cURL Command (c)"),
        (PaletteAction::ShowHelp, "Show Keybindings Help (?)"),
        (PaletteAction::Quit, "Quit xmres (q)"),
    ];
}

#[derive(Debug, Clone)]
pub enum ModalState {
    None,
    ProjectPicker {
        cwd: PathBuf,
        path_input: TextBuffer,
        recent: Vec<RecentProject>,
        selected: usize,
        focus_input: bool,
        error: Option<String>,
        allow_dismiss: bool,
    },
    NewRequest {
        name: TextBuffer,
        collection: TextBuffer,
        active_field: usize,
    },
    RenameRequest {
        collection_idx: usize,
        request_idx: usize,
        name: TextBuffer,
    },
    ConfirmDelete {
        collection_idx: usize,
        request_idx: usize,
        label: String,
    },
    Help,
}

#[derive(Debug)]
pub struct AppState {
    pub project: ProjectConfig,
    pub project_loaded: bool,
    pub environments: Vec<Environment>,
    pub active_env_idx: usize,
    pub collections: Vec<Collection>,
    pub selected_entry_idx: usize,
    pub current_collection_idx: Option<usize>,
    pub current_request: RequestSpec,
    pub url_buf: TextBuffer,
    pub focus: FocusPane,
    pub mode: InputMode,
    pub modal: ModalState,
    pub request_tab: RequestTab,
    pub response_tab: ResponseTab,
    pub active_field: RequestField,
    pub tab_editor_buf: TextBuffer,
    pub last_result: Option<ExecutionResult>,
    pub response_scroll: u16,
    pub is_loading: bool,
    pub status_message: String,
    pub palette_query: String,
    pub palette_selected: usize,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(
        project: ProjectConfig,
        environments: Vec<Environment>,
        collections: Vec<Collection>,
        project_loaded: bool,
    ) -> Self {
        let active_env_idx = project
            .default_environment
            .as_deref()
            .and_then(|name| environments.iter().position(|e| e.name == name))
            .unwrap_or(0);

        let initial_col_idx = collections
            .first()
            .filter(|c| !c.requests.is_empty())
            .map(|_| 0);
        let initial_req = collections
            .first()
            .and_then(|c| c.requests.first())
            .cloned()
            .unwrap_or_else(|| RequestSpec {
                url: "{{base_url}}".to_string(),
                ..Default::default()
            });

        let url_buf = TextBuffer::from_text(&initial_req.url);

        let mut state = Self {
            project,
            project_loaded,
            environments,
            active_env_idx,
            collections,
            selected_entry_idx: 0,
            current_collection_idx: initial_col_idx,
            current_request: initial_req,
            url_buf,
            focus: FocusPane::Request,
            mode: InputMode::Normal,
            modal: ModalState::None,
            request_tab: RequestTab::Body,
            response_tab: ResponseTab::Body,
            active_field: RequestField::Url,
            tab_editor_buf: TextBuffer::default(),
            last_result: None,
            response_scroll: 0,
            is_loading: false,
            status_message: "Ready. Press '?' for help, 'o' to open project, 'r' to send."
                .to_string(),
            palette_query: String::new(),
            palette_selected: 0,
            should_quit: false,
        };
        state.sync_tab_buffer_from_request();
        state
    }

    pub fn reload_project(
        &mut self,
        project: ProjectConfig,
        environments: Vec<Environment>,
        collections: Vec<Collection>,
    ) {
        let name = project.name.clone();
        *self = Self::new(project, environments, collections, true);
        self.status_message = format!("Opened project `{name}`");
    }

    pub fn active_environment(&self) -> Option<&Environment> {
        self.environments.get(self.active_env_idx)
    }

    pub fn cycle_environment(&mut self) {
        if !self.environments.is_empty() {
            self.active_env_idx = (self.active_env_idx + 1) % self.environments.len();
            let name = self.environments[self.active_env_idx].name.clone();
            self.status_message = format!("Switched environment to `{name}`");
        }
    }

    pub fn flattened_entries(&self) -> Vec<CollectionEntry> {
        let mut out = Vec::new();
        for (c_idx, col) in self.collections.iter().enumerate() {
            for (r_idx, req) in col.requests.iter().enumerate() {
                out.push(CollectionEntry {
                    collection_idx: c_idx,
                    request_idx: r_idx,
                    collection_name: col.name.clone(),
                    request: req.clone(),
                });
            }
        }
        out
    }

    pub fn load_selected_entry(&mut self) {
        let entries = self.flattened_entries();
        if let Some(entry) = entries.get(self.selected_entry_idx) {
            self.current_collection_idx = Some(entry.collection_idx);
            self.current_request = entry.request.clone();
            self.url_buf.set_text(&self.current_request.url);
            self.sync_tab_buffer_from_request();
            self.status_message = format!("Loaded `{}`", self.current_request.name);
        }
    }

    pub fn sync_url_from_buffer(&mut self) {
        self.current_request.url = self.url_buf.as_str().to_string();
    }

    pub fn sync_tab_buffer_from_request(&mut self) {
        let text = match self.request_tab {
            RequestTab::Body => match &self.current_request.body {
                RequestBody::None => String::new(),
                RequestBody::Json(s) => s.clone(),
                RequestBody::Raw { content, .. } => content.clone(),
                RequestBody::FormUrlEncoded(items) => items
                    .iter()
                    .map(|kv| format!("{}={}", kv.key, kv.value))
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
            RequestTab::Headers => self
                .current_request
                .headers
                .iter()
                .map(|kv| format!("{}: {}", kv.key, kv.value))
                .collect::<Vec<_>>()
                .join("\n"),
            RequestTab::Query => self
                .current_request
                .query
                .iter()
                .map(|kv| format!("{}={}", kv.key, kv.value))
                .collect::<Vec<_>>()
                .join("\n"),
            RequestTab::Auth => match &self.current_request.auth {
                AuthConfig::None => String::new(),
                AuthConfig::Bearer { token } => format!("bearer {token}"),
                AuthConfig::Basic { username, password } => format!("basic {username}:{password}"),
                AuthConfig::ApiKey { key, value, .. } => format!("apikey {key}={value}"),
            },
            RequestTab::Tests => self.current_request.tests.join("\n"),
        };
        self.tab_editor_buf.set_text(text);
    }

    pub fn apply_tab_buffer_to_request(&mut self) {
        self.sync_url_from_buffer();
        let raw = self.tab_editor_buf.as_str();
        let buf = raw.trim().to_string();
        match self.request_tab {
            RequestTab::Body => {
                if buf.is_empty() {
                    self.current_request.body = RequestBody::None;
                } else {
                    self.current_request.body = RequestBody::Json(raw.to_string());
                }
            }
            RequestTab::Headers => {
                self.current_request.headers = buf
                    .lines()
                    .filter_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        Some(KeyValue::new(k.trim(), v.trim()))
                    })
                    .collect();
            }
            RequestTab::Query => {
                self.current_request.query = buf
                    .lines()
                    .filter_map(|line| {
                        let (k, v) = line.split_once('=')?;
                        Some(KeyValue::new(k.trim(), v.trim()))
                    })
                    .collect();
            }
            RequestTab::Auth => {
                if buf.is_empty() {
                    self.current_request.auth = AuthConfig::None;
                } else if let Some(rest) = buf.strip_prefix("bearer ") {
                    self.current_request.auth = AuthConfig::Bearer {
                        token: rest.trim().to_string(),
                    };
                } else if let Some(rest) = buf.strip_prefix("basic ") {
                    if let Some((u, p)) = rest.split_once(':') {
                        self.current_request.auth = AuthConfig::Basic {
                            username: u.trim().to_string(),
                            password: p.trim().to_string(),
                        };
                    }
                } else if let Some(rest) = buf.strip_prefix("apikey ")
                    && let Some((k, v)) = rest.split_once('=')
                {
                    self.current_request.auth = AuthConfig::ApiKey {
                        key: k.trim().to_string(),
                        value: v.trim().to_string(),
                        location: xmres_core::ApiKeyLocation::Header,
                    };
                }
            }
            RequestTab::Tests => {
                self.current_request.tests = buf
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(ToString::to_string)
                    .collect();
            }
        }
    }

    pub fn filtered_palette_actions(&self) -> Vec<(PaletteAction, &'static str)> {
        let q = self.palette_query.trim().to_ascii_lowercase();
        PaletteAction::ALL
            .iter()
            .copied()
            .filter(|(_, label)| q.is_empty() || label.to_ascii_lowercase().contains(&q))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xmres_core::HttpMethod;

    #[test]
    fn cycles_environment_and_tabs() {
        let proj = ProjectConfig::default();
        let envs = vec![
            Environment {
                name: "local".into(),
                ..Default::default()
            },
            Environment {
                name: "staging".into(),
                ..Default::default()
            },
        ];
        let mut state = AppState::new(proj, envs, vec![], true);
        assert_eq!(state.active_environment().unwrap().name, "local");
        state.cycle_environment();
        assert_eq!(state.active_environment().unwrap().name, "staging");

        assert_eq!(state.request_tab, RequestTab::Body);
        assert_eq!(state.request_tab.next(), RequestTab::Headers);
        assert_eq!(state.request_tab.prev(), RequestTab::Tests);
    }

    #[test]
    fn applies_headers_and_body_buffers_to_request() {
        let mut state = AppState::new(ProjectConfig::default(), vec![], vec![], true);
        state.request_tab = RequestTab::Headers;
        state
            .tab_editor_buf
            .set_text("Accept: application/json\nX-Trace: 123");
        state.apply_tab_buffer_to_request();
        assert_eq!(state.current_request.headers.len(), 2);
        assert_eq!(state.current_request.headers[1].key, "X-Trace");

        state.current_request.method = state.current_request.method.next();
        assert_eq!(state.current_request.method, HttpMethod::Post);
    }
}
