use std::path::PathBuf;

use ratatui::layout::Rect;
use xmres_core::{
    ApiKeyLocation, AuthConfig, Collection, Environment, ExecutionResult, KeyValue, ProjectConfig,
    RequestBody, RequestSpec, SecretSource,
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
    TabContent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthKind {
    None,
    Bearer,
    Basic,
    ApiKey,
}

impl AuthKind {
    pub const ALL: [AuthKind; 4] = [
        AuthKind::None,
        AuthKind::Bearer,
        AuthKind::Basic,
        AuthKind::ApiKey,
    ];

    pub fn title(self) -> &'static str {
        match self {
            AuthKind::None => "None",
            AuthKind::Bearer => "Bearer",
            AuthKind::Basic => "Basic",
            AuthKind::ApiKey => "API Key",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|k| *k == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|k| *k == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone)]
pub struct AuthFormState {
    pub kind: AuthKind,
    pub field_idx: usize,
    pub token: TextBuffer,
    pub username: TextBuffer,
    pub password: TextBuffer,
    pub api_key: TextBuffer,
    pub api_value: TextBuffer,
    pub api_location: ApiKeyLocation,
}

impl Default for AuthFormState {
    fn default() -> Self {
        Self {
            kind: AuthKind::None,
            field_idx: 0,
            token: TextBuffer::default(),
            username: TextBuffer::default(),
            password: TextBuffer::default(),
            api_key: TextBuffer::default(),
            api_value: TextBuffer::default(),
            api_location: ApiKeyLocation::Header,
        }
    }
}

impl AuthFormState {
    pub fn from_config(auth: &AuthConfig) -> Self {
        let mut s = Self::default();
        match auth {
            AuthConfig::None => s.kind = AuthKind::None,
            AuthConfig::Bearer { token } => {
                s.kind = AuthKind::Bearer;
                s.token.set_text(token);
            }
            AuthConfig::Basic { username, password } => {
                s.kind = AuthKind::Basic;
                s.username.set_text(username);
                s.password.set_text(password);
            }
            AuthConfig::ApiKey {
                key,
                value,
                location,
            } => {
                s.kind = AuthKind::ApiKey;
                s.api_key.set_text(key);
                s.api_value.set_text(value);
                s.api_location = *location;
            }
        }
        s
    }

    pub fn to_config(&self) -> AuthConfig {
        match self.kind {
            AuthKind::None => AuthConfig::None,
            AuthKind::Bearer => AuthConfig::Bearer {
                token: self.token.as_str().to_string(),
            },
            AuthKind::Basic => AuthConfig::Basic {
                username: self.username.as_str().to_string(),
                password: self.password.as_str().to_string(),
            },
            AuthKind::ApiKey => AuthConfig::ApiKey {
                key: self.api_key.as_str().to_string(),
                value: self.api_value.as_str().to_string(),
                location: self.api_location,
            },
        }
    }

    pub fn field_count(&self) -> usize {
        match self.kind {
            AuthKind::None => 0,
            AuthKind::Bearer => 1,
            AuthKind::Basic => 2,
            AuthKind::ApiKey => 2,
        }
    }

    pub fn active_buffer(&self) -> Option<&TextBuffer> {
        match (self.kind, self.field_idx) {
            (AuthKind::Bearer, 0) => Some(&self.token),
            (AuthKind::Basic, 0) => Some(&self.username),
            (AuthKind::Basic, 1) => Some(&self.password),
            (AuthKind::ApiKey, 0) => Some(&self.api_key),
            (AuthKind::ApiKey, 1) => Some(&self.api_value),
            _ => None,
        }
    }

    pub fn active_buffer_mut(&mut self) -> Option<&mut TextBuffer> {
        match (self.kind, self.field_idx) {
            (AuthKind::Bearer, 0) => Some(&mut self.token),
            (AuthKind::Basic, 0) => Some(&mut self.username),
            (AuthKind::Basic, 1) => Some(&mut self.password),
            (AuthKind::ApiKey, 0) => Some(&mut self.api_key),
            (AuthKind::ApiKey, 1) => Some(&mut self.api_value),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct KvTableState {
    pub selected_row: usize,
    pub selected_col: usize, // 0 = key, 1 = value
    pub edit_buf: TextBuffer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeDrag {
    Sidebar,
    Vertical,
}

#[derive(Debug, Clone, Default)]
pub struct LayoutMap {
    pub main_area: Rect,
    pub right_area: Rect,
    pub project_tab_rects: Vec<(usize, Rect)>,
    pub new_tab_btn: Rect,
    pub env_btn: Rect,
    pub open_btn: Rect,
    pub help_btn: Rect,
    pub collections_pane: Rect,
    pub collection_items_top_y: u16,
    pub request_pane: Rect,
    pub method_btn: Rect,
    pub url_box: Rect,
    pub send_btn: Rect,
    pub req_tab_rects: Vec<(RequestTab, Rect)>,
    pub req_content: Rect,
    pub response_pane: Rect,
    pub resp_tab_rects: Vec<(ResponseTab, Rect)>,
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
    ToggleSidebar,
    SendRequest,
    CancelRequest,
    NewRequest,
    SaveRequest,
    RenameRequest,
    DeleteRequest,
    ManageEnvironments,
    CycleEnvironment,
    OpenExternalEditor,
    ShowCurl,
    ShowHelp,
    Quit,
}

impl PaletteAction {
    pub const ALL: [(PaletteAction, &'static str); 14] = [
        (PaletteAction::OpenProject, "Open / Init Project (o)"),
        (
            PaletteAction::ToggleSidebar,
            "Toggle Collections Sidebar (\\)",
        ),
        (PaletteAction::SendRequest, "Send Request (r / F5)"),
        (
            PaletteAction::CancelRequest,
            "Cancel In-Flight Request (Esc)",
        ),
        (PaletteAction::NewRequest, "New Request (n)"),
        (PaletteAction::SaveRequest, "Save Request (s / Ctrl+S)"),
        (PaletteAction::RenameRequest, "Rename Selected Request (R)"),
        (PaletteAction::DeleteRequest, "Delete Selected Request (d)"),
        (PaletteAction::ManageEnvironments, "Manage Environments (E)"),
        (PaletteAction::CycleEnvironment, "Cycle Environment"),
        (
            PaletteAction::OpenExternalEditor,
            "Edit Body in $EDITOR (e)",
        ),
        (PaletteAction::ShowCurl, "View cURL Command (c)"),
        (PaletteAction::ShowHelp, "Show Keybindings Help (?)"),
        (PaletteAction::Quit, "Quit xmres (q)"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerView {
    PathInput,
    Recent,
    Browse,
}

#[derive(Debug, Clone)]
pub struct DirEntryItem {
    pub name: String,
    pub path: PathBuf,
    pub is_xmres_project: bool,
}

pub fn load_dir_entries(dir: &std::path::Path) -> Vec<DirEntryItem> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<DirEntryItem> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            if !path.is_dir() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let is_xmres_project = path.join(".xmres").join("project.yaml").exists();
            Some(DirEntryItem {
                name,
                path,
                is_xmres_project,
            })
        })
        .collect();

    items.sort_by(|a, b| {
        b.is_xmres_project
            .cmp(&a.is_xmres_project)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    items
}

pub fn autocomplete_path(buf: &mut TextBuffer) {
    let raw = buf.as_str().trim();
    if raw.is_empty() {
        return;
    }
    let path = PathBuf::from(raw);
    let (parent, prefix) = if raw.ends_with('/') {
        (path.as_path(), "")
    } else {
        let p = path.parent().unwrap_or_else(|| std::path::Path::new("/"));
        let pref = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        (p, pref)
    };

    let Ok(rd) = std::fs::read_dir(parent) else {
        return;
    };
    let mut matches: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            if !e.path().is_dir() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(prefix) {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    matches.sort();

    if matches.is_empty() {
        return;
    }

    let completed = if matches.len() == 1 {
        let mut p = parent.join(&matches[0]).display().to_string();
        if !p.ends_with('/') {
            p.push('/');
        }
        p
    } else {
        let first = &matches[0];
        let mut common_len = first.len();
        for m in &matches[1..] {
            common_len = first
                .chars()
                .zip(m.chars())
                .take(common_len)
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum();
        }
        let common = &first[..common_len];
        parent.join(common).display().to_string()
    };

    buf.set_text(completed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvManagerFocus {
    EnvList,
    Entries,
}

#[derive(Debug, Clone)]
pub enum EnvManagerSubModal {
    None,
    CreateEnv {
        name: TextBuffer,
    },
    RenameEnv {
        old_name: String,
        name: TextBuffer,
    },
    ConfirmDeleteEnv {
        name: String,
    },
    EditVar {
        original_key: Option<String>,
        key: TextBuffer,
        value: TextBuffer,
        active_field: usize,
    },
    EditSecret {
        original_key: Option<String>,
        key: TextBuffer,
        value: TextBuffer,
        source: SecretSource,
        active_field: usize,
    },
    ConfirmDeleteEntry {
        is_secret: bool,
        key: String,
    },
}

#[derive(Debug, Clone)]
pub enum ModalState {
    None,
    EnvManager {
        env_selected: usize,
        entry_selected: usize,
        focus: EnvManagerFocus,
        sub_modal: EnvManagerSubModal,
        error: Option<String>,
    },
    ProjectPicker {
        cwd: PathBuf,
        browse_dir: PathBuf,
        dir_entries: Vec<DirEntryItem>,
        dir_selected: usize,
        path_input: TextBuffer,
        recent: Vec<RecentProject>,
        recent_selected: usize,
        view: PickerView,
        editing: bool,
        error: Option<String>,
        allow_dismiss: bool,
    },
    NewRequest {
        name: TextBuffer,
        collection: TextBuffer,
        active_field: usize,
        editing: bool,
    },
    RenameRequest {
        collection_idx: usize,
        request_idx: usize,
        name: TextBuffer,
        editing: bool,
    },
    ConfirmDelete {
        collection_idx: usize,
        request_idx: usize,
        label: String,
    },
    Help,
}

#[derive(Debug, Clone)]
pub struct ProjectTabSnapshot {
    pub root: PathBuf,
    pub project: ProjectConfig,
    pub environments: Vec<Environment>,
    pub active_env_idx: usize,
    pub collections: Vec<Collection>,
    pub selected_entry_idx: usize,
    pub current_collection_idx: Option<usize>,
    pub current_request: RequestSpec,
    pub url_buf: TextBuffer,
    pub request_tab: RequestTab,
    pub response_tab: ResponseTab,
    pub active_field: RequestField,
    pub body_buf: TextBuffer,
    pub kv_state: KvTableState,
    pub auth_form: AuthFormState,
    pub tests_selected: usize,
    pub tests_edit_buf: TextBuffer,
    pub last_result: Option<ExecutionResult>,
    pub response_scroll: u16,
    pub is_loading: bool,
}

#[derive(Debug)]
pub struct AppState {
    pub tabs: Vec<ProjectTabSnapshot>,
    pub active_tab_idx: usize,
    pub project_root: PathBuf,
    pub project: ProjectConfig,
    pub project_loaded: bool,
    pub environments: Vec<Environment>,
    pub active_env_idx: usize,
    pub collections: Vec<Collection>,
    pub show_sidebar: bool,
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
    pub body_buf: TextBuffer,
    pub kv_state: KvTableState,
    pub auth_form: AuthFormState,
    pub tests_selected: usize,
    pub tests_edit_buf: TextBuffer,
    pub last_result: Option<ExecutionResult>,
    pub response_scroll: u16,
    pub is_loading: bool,
    pub status_message: String,
    pub palette_query: String,
    pub palette_selected: usize,
    pub var_ac_selected: usize,
    pub var_ac_dismissed: bool,
    pub sidebar_pct: u16,
    pub request_pct: u16,
    pub resize_drag: Option<ResizeDrag>,
    pub zoomed_pane: Option<FocusPane>,
    pub response_wrap: bool,
    pub response_hscroll: u16,
    pub response_search_active: bool,
    pub response_search_buf: TextBuffer,
    pub response_search_query: String,
    pub response_search_match_idx: usize,
    pub layout: LayoutMap,
    pub pending_save_request: Option<RequestSpec>,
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

        let mut state = Self {
            tabs: Vec::new(),
            active_tab_idx: 0,
            project_root: PathBuf::new(),
            project,
            project_loaded,
            environments,
            active_env_idx,
            collections,
            show_sidebar: true,
            selected_entry_idx: 0,
            current_collection_idx: initial_col_idx,
            url_buf: TextBuffer::from_text(&initial_req.url),
            current_request: initial_req,
            focus: FocusPane::Request,
            mode: InputMode::Normal,
            modal: ModalState::None,
            request_tab: RequestTab::Body,
            response_tab: ResponseTab::Body,
            active_field: RequestField::Url,
            body_buf: TextBuffer::default(),
            kv_state: KvTableState::default(),
            auth_form: AuthFormState::default(),
            tests_selected: 0,
            tests_edit_buf: TextBuffer::default(),
            last_result: None,
            response_scroll: 0,
            is_loading: false,
            status_message: String::new(),
            palette_query: String::new(),
            palette_selected: 0,
            var_ac_selected: 0,
            var_ac_dismissed: false,
            sidebar_pct: 25,
            request_pct: 46,
            resize_drag: None,
            zoomed_pane: None,
            response_wrap: true,
            response_hscroll: 0,
            response_search_active: false,
            response_search_buf: TextBuffer::default(),
            response_search_query: String::new(),
            response_search_match_idx: 0,
            layout: LayoutMap::default(),
            pending_save_request: None,
            should_quit: false,
        };
        state.sync_forms_from_request();
        state
    }

    pub fn save_active_tab_snapshot(&mut self) {
        if !self.project_loaded {
            return;
        }
        let snap = ProjectTabSnapshot {
            root: self.project_root.clone(),
            project: self.project.clone(),
            environments: self.environments.clone(),
            active_env_idx: self.active_env_idx,
            collections: self.collections.clone(),
            selected_entry_idx: self.selected_entry_idx,
            current_collection_idx: self.current_collection_idx,
            current_request: self.current_request.clone(),
            url_buf: self.url_buf.clone(),
            request_tab: self.request_tab,
            response_tab: self.response_tab,
            active_field: self.active_field,
            body_buf: self.body_buf.clone(),
            kv_state: self.kv_state.clone(),
            auth_form: self.auth_form.clone(),
            tests_selected: self.tests_selected,
            tests_edit_buf: self.tests_edit_buf.clone(),
            last_result: self.last_result.clone(),
            response_scroll: self.response_scroll,
            is_loading: self.is_loading,
        };
        if let Some(slot) = self.tabs.get_mut(self.active_tab_idx) {
            *slot = snap;
        } else {
            self.tabs.push(snap);
            self.active_tab_idx = self.tabs.len() - 1;
        }
    }

    pub fn restore_tab(&mut self, idx: usize) {
        let Some(snap) = self.tabs.get(idx).cloned() else {
            return;
        };
        self.active_tab_idx = idx;
        self.project_root = snap.root;
        self.project = snap.project;
        self.project_loaded = true;
        self.environments = snap.environments;
        self.active_env_idx = snap.active_env_idx;
        self.collections = snap.collections;
        self.selected_entry_idx = snap.selected_entry_idx;
        self.current_collection_idx = snap.current_collection_idx;
        self.current_request = snap.current_request;
        self.url_buf = snap.url_buf;
        self.request_tab = snap.request_tab;
        self.response_tab = snap.response_tab;
        self.active_field = snap.active_field;
        self.body_buf = snap.body_buf;
        self.kv_state = snap.kv_state;
        self.auth_form = snap.auth_form;
        self.tests_selected = snap.tests_selected;
        self.tests_edit_buf = snap.tests_edit_buf;
        self.last_result = snap.last_result;
        self.response_scroll = snap.response_scroll;
        self.is_loading = snap.is_loading;
        self.mode = InputMode::Normal;
        self.status_message = format!("Tab: {}", self.project.name);
    }

    pub fn open_or_switch_project(
        &mut self,
        root: PathBuf,
        project: ProjectConfig,
        environments: Vec<Environment>,
        collections: Vec<Collection>,
    ) {
        let canonical = std::fs::canonicalize(&root).unwrap_or(root);
        if self.project_loaded {
            self.save_active_tab_snapshot();
        }
        if let Some(existing_idx) = self.tabs.iter().position(|t| t.root == canonical) {
            self.restore_tab(existing_idx);
            return;
        }

        let fresh = Self::new(project, environments, collections, true);
        let snap = ProjectTabSnapshot {
            root: canonical,
            project: fresh.project,
            environments: fresh.environments,
            active_env_idx: fresh.active_env_idx,
            collections: fresh.collections,
            selected_entry_idx: fresh.selected_entry_idx,
            current_collection_idx: fresh.current_collection_idx,
            current_request: fresh.current_request,
            url_buf: fresh.url_buf,
            request_tab: fresh.request_tab,
            response_tab: fresh.response_tab,
            active_field: fresh.active_field,
            body_buf: fresh.body_buf,
            kv_state: fresh.kv_state,
            auth_form: fresh.auth_form,
            tests_selected: fresh.tests_selected,
            tests_edit_buf: fresh.tests_edit_buf,
            last_result: None,
            response_scroll: 0,
            is_loading: false,
        };
        self.tabs.push(snap);
        let new_idx = self.tabs.len() - 1;
        self.restore_tab(new_idx);
        self.status_message = format!("Opened `{}`", self.project.name);
    }

    pub fn switch_project_tab(&mut self, idx: usize) {
        if idx < self.tabs.len() && idx != self.active_tab_idx {
            self.save_active_tab_snapshot();
            self.restore_tab(idx);
        }
    }

    pub fn next_project_tab(&mut self) {
        if self.tabs.len() > 1 {
            let next = (self.active_tab_idx + 1) % self.tabs.len();
            self.switch_project_tab(next);
        }
    }

    pub fn prev_project_tab(&mut self) {
        if self.tabs.len() > 1 {
            let prev = (self.active_tab_idx + self.tabs.len() - 1) % self.tabs.len();
            self.switch_project_tab(prev);
        }
    }

    pub fn close_active_project_tab(&mut self) -> bool {
        if self.tabs.is_empty() {
            self.project_loaded = false;
            return false;
        }
        self.tabs.remove(self.active_tab_idx);
        if self.tabs.is_empty() {
            self.project_loaded = false;
            return false;
        }
        let next_idx = self.active_tab_idx.min(self.tabs.len() - 1);
        self.restore_tab(next_idx);
        true
    }

    pub fn enter_scratchpad(&mut self) {
        self.modal = ModalState::None;
        self.show_sidebar = false;
        self.focus = FocusPane::Request;
        self.active_field = RequestField::Url;
        if self.url_buf.as_str() == "{{base_url}}" {
            self.url_buf.clear();
            self.current_request.url.clear();
        }
        self.status_message =
            "Scratchpad mode (no project) — press 's' to save to a project".to_string();
    }

    pub fn reload_project(
        &mut self,
        project: ProjectConfig,
        environments: Vec<Environment>,
        collections: Vec<Collection>,
    ) {
        let root = self.project_root.clone();
        self.open_or_switch_project(root, project, environments, collections);
    }

    pub fn active_environment(&self) -> Option<&Environment> {
        self.environments.get(self.active_env_idx)
    }

    pub fn active_insert_buffer(&self) -> Option<&TextBuffer> {
        if self.mode != InputMode::Insert {
            return None;
        }
        if self.active_field == RequestField::Url {
            return Some(&self.url_buf);
        }
        match self.request_tab {
            RequestTab::Body => Some(&self.body_buf),
            RequestTab::Headers | RequestTab::Query => Some(&self.kv_state.edit_buf),
            RequestTab::Auth => self.auth_form.active_buffer(),
            RequestTab::Tests => Some(&self.tests_edit_buf),
        }
    }

    pub fn active_insert_buffer_mut(&mut self) -> Option<&mut TextBuffer> {
        if self.mode != InputMode::Insert {
            return None;
        }
        if self.active_field == RequestField::Url {
            return Some(&mut self.url_buf);
        }
        match self.request_tab {
            RequestTab::Body => Some(&mut self.body_buf),
            RequestTab::Headers | RequestTab::Query => Some(&mut self.kv_state.edit_buf),
            RequestTab::Auth => self.auth_form.active_buffer_mut(),
            RequestTab::Tests => Some(&mut self.tests_edit_buf),
        }
    }

    pub fn var_autocomplete_candidates(&self) -> Option<(String, Vec<(bool, String, String)>)> {
        if self.mode != InputMode::Insert || self.var_ac_dismissed {
            return None;
        }
        let buf = self.active_insert_buffer()?;
        let cursor = buf.cursor().min(buf.as_str().len());
        let before = &buf.as_str()[..cursor];
        let start = before.rfind("{{")?;
        let after = &before[start + 2..];
        if after.contains("}}") || after.contains('\n') {
            return None;
        }
        let env = self.active_environment()?;
        let query = after.trim_start();
        let needle = query.strip_prefix("env.").unwrap_or(query).to_lowercase();

        let mut items: Vec<(bool, String, String)> = env
            .variables
            .iter()
            .filter(|(k, _)| needle.is_empty() || k.to_lowercase().contains(&needle))
            .map(|(k, v)| (false, k.clone(), v.clone()))
            .chain(
                env.secrets
                    .iter()
                    .filter(|(k, _)| needle.is_empty() || k.to_lowercase().contains(&needle))
                    .map(|(k, r)| (true, k.clone(), format!("•••• ({:?})", r.source))),
            )
            .collect();
        items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if items.is_empty() {
            return None;
        }
        Some((after.to_string(), items))
    }

    pub fn accept_var_autocomplete(&mut self) -> bool {
        let Some((after, items)) = self.var_autocomplete_candidates() else {
            return false;
        };
        let idx = self.var_ac_selected.min(items.len() - 1);
        let chosen_key = items[idx].1.clone();
        let prefix_chars = after.chars().count();
        let insert_text = if after.trim_start().starts_with("env.") {
            format!("env.{chosen_key}}}}}")
        } else {
            format!("{chosen_key}}}}}")
        };
        if let Some(buf) = self.active_insert_buffer_mut() {
            for _ in 0..prefix_chars {
                buf.backspace();
            }
            for c in insert_text.chars() {
                buf.insert_char(c);
            }
            self.var_ac_selected = 0;
            self.var_ac_dismissed = false;
            true
        } else {
            false
        }
    }

    pub fn open_env_manager(&mut self) {
        let env_selected = if self.environments.is_empty() {
            0
        } else {
            self.active_env_idx.min(self.environments.len() - 1)
        };
        self.modal = ModalState::EnvManager {
            env_selected,
            entry_selected: 0,
            focus: EnvManagerFocus::EnvList,
            sub_modal: EnvManagerSubModal::None,
            error: None,
        };
    }

    pub fn cycle_environment(&mut self) {
        if !self.environments.is_empty() {
            self.active_env_idx = (self.active_env_idx + 1) % self.environments.len();
            let name = self.environments[self.active_env_idx].name.clone();
            self.status_message = format!("Env: {name}");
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
            self.sync_forms_from_request();
            self.status_message = format!("Loaded `{}`", self.current_request.name);
        }
    }

    pub fn sync_forms_from_request(&mut self) {
        self.url_buf.set_text(&self.current_request.url);
        let body_text = match &self.current_request.body {
            RequestBody::None => String::new(),
            RequestBody::Json(s) => s.clone(),
            RequestBody::Raw { content, .. } => content.clone(),
            RequestBody::FormUrlEncoded(items) => items
                .iter()
                .map(|kv| format!("{}={}", kv.key, kv.value))
                .collect::<Vec<_>>()
                .join("\n"),
        };
        self.body_buf.set_text(body_text);
        self.auth_form = AuthFormState::from_config(&self.current_request.auth);
        self.kv_state.selected_row = 0;
        self.tests_selected = 0;
    }

    pub fn apply_forms_to_request(&mut self) {
        self.current_request.url = self.url_buf.as_str().to_string();
        let body_str = self.body_buf.as_str();
        if body_str.trim().is_empty() {
            self.current_request.body = RequestBody::None;
        } else {
            self.current_request.body = RequestBody::Json(body_str.to_string());
        }
        self.current_request.auth = self.auth_form.to_config();
    }

    pub fn active_kv_list(&self) -> &[KeyValue] {
        match self.request_tab {
            RequestTab::Headers => &self.current_request.headers,
            RequestTab::Query => &self.current_request.query,
            _ => &[],
        }
    }

    pub fn active_kv_list_mut(&mut self) -> Option<&mut Vec<KeyValue>> {
        match self.request_tab {
            RequestTab::Headers => Some(&mut self.current_request.headers),
            RequestTab::Query => Some(&mut self.current_request.query),
            _ => None,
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
    fn cycles_environment_and_auth_form_roundtrips() {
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
        state.cycle_environment();
        assert_eq!(state.active_environment().unwrap().name, "staging");

        state.auth_form.kind = AuthKind::Bearer;
        state.auth_form.token.set_text("tok-999");
        state.apply_forms_to_request();
        assert_eq!(
            state.current_request.auth,
            AuthConfig::Bearer {
                token: "tok-999".into()
            }
        );

        state.current_request.method = state.current_request.method.next();
        assert_eq!(state.current_request.method, HttpMethod::Post);
    }
}
