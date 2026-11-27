use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::Instant;

use ratatui::layout::Rect;
use ratatui::text::Line;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xmres_core::{
    ApiKeyLocation, AuthConfig, Collection, Environment, ExecutionResult, HttpMethod, KeyValue,
    MultipartField, ProjectConfig, RequestBody, RequestSpec, SecretSource,
};
use xmres_http_client::HttpClient;
use xmres_storage::history::HistoryEntry;
use xmres_storage::recent::RecentProject;

use crate::text_edit::TextBuffer;
use crate::theme::{Theme, ThemeKind};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResponseTab {
    Body,
    Headers,
    Timing,
    Tests,
    Curl,
}

impl ResponseTab {
    pub const ALL: [ResponseTab; 5] = [
        ResponseTab::Body,
        ResponseTab::Headers,
        ResponseTab::Timing,
        ResponseTab::Tests,
        ResponseTab::Curl,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ResponseTab::Body => "Body",
            ResponseTab::Headers => "Headers",
            ResponseTab::Timing => "Timing",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind {
    #[default]
    None,
    Json,
    FormUrlEncoded,
    Multipart,
    Raw,
}

impl BodyKind {
    pub const ALL: [BodyKind; 5] = [
        BodyKind::None,
        BodyKind::Json,
        BodyKind::FormUrlEncoded,
        BodyKind::Multipart,
        BodyKind::Raw,
    ];

    pub fn title(self) -> &'static str {
        match self {
            BodyKind::None => "None",
            BodyKind::Json => "JSON",
            BodyKind::FormUrlEncoded => "Form",
            BodyKind::Multipart => "Multipart",
            BodyKind::Raw => "Raw",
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

    pub fn editor_extension(self) -> &'static str {
        match self {
            BodyKind::Json => "json",
            BodyKind::FormUrlEncoded | BodyKind::Multipart | BodyKind::Raw | BodyKind::None => {
                "txt"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthKind {
    None,
    Bearer,
    Basic,
    ApiKey,
    OAuth2,
}

impl AuthKind {
    pub const ALL: [AuthKind; 5] = [
        AuthKind::None,
        AuthKind::Bearer,
        AuthKind::Basic,
        AuthKind::ApiKey,
        AuthKind::OAuth2,
    ];

    pub fn title(self) -> &'static str {
        match self {
            AuthKind::None => "None",
            AuthKind::Bearer => "Bearer",
            AuthKind::Basic => "Basic",
            AuthKind::ApiKey => "API Key",
            AuthKind::OAuth2 => "OAuth 2.0",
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
    pub oauth_grant: xmres_core::OAuth2GrantType,
    pub oauth_token_url: TextBuffer,
    pub oauth_auth_url: TextBuffer,
    pub oauth_client_id: TextBuffer,
    pub oauth_client_secret: TextBuffer,
    pub oauth_scope: TextBuffer,
    pub oauth_use_pkce: bool,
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
            oauth_grant: xmres_core::OAuth2GrantType::ClientCredentials,
            oauth_token_url: TextBuffer::default(),
            oauth_auth_url: TextBuffer::default(),
            oauth_client_id: TextBuffer::default(),
            oauth_client_secret: TextBuffer::default(),
            oauth_scope: TextBuffer::default(),
            oauth_use_pkce: true,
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
            AuthConfig::OAuth2 {
                grant_type,
                token_url,
                auth_url,
                client_id,
                client_secret,
                scope,
                use_pkce,
                ..
            } => {
                s.kind = AuthKind::OAuth2;
                s.oauth_grant = *grant_type;
                s.oauth_token_url.set_text(token_url);
                s.oauth_auth_url.set_text(auth_url.as_deref().unwrap_or(""));
                s.oauth_client_id.set_text(client_id);
                s.oauth_client_secret.set_text(client_secret);
                s.oauth_scope.set_text(scope.as_deref().unwrap_or(""));
                s.oauth_use_pkce = *use_pkce;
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
            AuthKind::OAuth2 => AuthConfig::OAuth2 {
                grant_type: self.oauth_grant,
                token_url: self.oauth_token_url.as_str().to_string(),
                auth_url: (!self.oauth_auth_url.as_str().trim().is_empty())
                    .then(|| self.oauth_auth_url.as_str().to_string()),
                client_id: self.oauth_client_id.as_str().to_string(),
                client_secret: self.oauth_client_secret.as_str().to_string(),
                scope: (!self.oauth_scope.as_str().trim().is_empty())
                    .then(|| self.oauth_scope.as_str().to_string()),
                refresh_token: None,
                access_token: None,
                use_pkce: self.oauth_use_pkce,
            },
        }
    }

    pub fn field_count(&self) -> usize {
        match self.kind {
            AuthKind::None => 0,
            AuthKind::Bearer => 1,
            AuthKind::Basic => 2,
            AuthKind::ApiKey => 2,
            AuthKind::OAuth2 => 5,
        }
    }

    pub fn active_buffer(&self) -> Option<&TextBuffer> {
        match (self.kind, self.field_idx) {
            (AuthKind::Bearer, 0) => Some(&self.token),
            (AuthKind::Basic, 0) => Some(&self.username),
            (AuthKind::Basic, 1) => Some(&self.password),
            (AuthKind::ApiKey, 0) => Some(&self.api_key),
            (AuthKind::ApiKey, 1) => Some(&self.api_value),
            (AuthKind::OAuth2, 0) => Some(&self.oauth_token_url),
            (AuthKind::OAuth2, 1) => Some(&self.oauth_auth_url),
            (AuthKind::OAuth2, 2) => Some(&self.oauth_client_id),
            (AuthKind::OAuth2, 3) => Some(&self.oauth_client_secret),
            (AuthKind::OAuth2, 4) => Some(&self.oauth_scope),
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
            (AuthKind::OAuth2, 0) => Some(&mut self.oauth_token_url),
            (AuthKind::OAuth2, 1) => Some(&mut self.oauth_auth_url),
            (AuthKind::OAuth2, 2) => Some(&mut self.oauth_client_id),
            (AuthKind::OAuth2, 3) => Some(&mut self.oauth_client_secret),
            (AuthKind::OAuth2, 4) => Some(&mut self.oauth_scope),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct KvTableState {
    pub selected_row: usize,
    pub selected_col: usize, // 0 = key, 1 = value
    pub edit_buf: TextBuffer,
    pub scroll_offset: usize,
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
    pub history_btn: Rect,
    pub theme_btn: Rect,
    pub env_btn: Rect,
    pub open_btn: Rect,
    pub help_btn: Rect,
    pub collections_pane: Rect,
    pub collection_list_area: Rect,
    pub request_pane: Rect,
    pub method_btn: Rect,
    pub url_box: Rect,
    pub send_btn: Rect,
    pub req_tab_rects: Vec<(RequestTab, Rect)>,
    pub req_content: Rect,
    pub body_type_rects: Vec<(BodyKind, Rect)>,
    pub body_editor_area: Rect,
    pub kv_rows_top_y: u16,
    pub auth_kind_rects: Vec<(AuthKind, Rect)>,
    pub auth_fields_top_y: u16,
    pub tests_rows_top_y: u16,
    pub response_pane: Rect,
    pub resp_tab_rects: Vec<(ResponseTab, Rect)>,
    pub copy_btn: Rect,

    // Modal hit areas for mouse interaction inside dialogs.
    pub modal_outer: Rect,
    pub modal_input: Rect,
    pub modal_left: Rect,
    pub modal_right: Rect,
    pub modal_left_scroll: usize,
    pub modal_right_scroll: usize,
}

/// Lightweight row projection for the collapsible Collections tree (no `RequestSpec` cloning).
#[derive(Debug, Clone)]
pub enum CollectionTreeRow {
    GroupHeader {
        collection_idx: usize,
        id: String,
        name: String,
        count: usize,
        collapsed: bool,
    },
    RequestItem {
        collection_idx: usize,
        request_idx: usize,
        method: HttpMethod,
        name: String,
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseCacheKey {
    pub result_id: Option<Uuid>,
    pub response_tab: ResponseTab,
    pub theme_kind: ThemeKind,
    pub search_query: String,
    pub curl_fingerprint: u64,
    pub fold_fingerprint: u64,
}

#[derive(Debug, Clone)]
pub struct CachedResponseView {
    pub key: ResponseCacheKey,
    pub plain_text: String,
    pub styled_lines: Vec<Line<'static>>,
    pub match_lines: Vec<usize>,
    pub line_paths: Vec<String>,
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
    OpenHistory,
    CopyResponseOrCurl,
    FormatJsonBody,
    FilterCollections,
    CycleTheme,
    OpenExternalEditor,
    ShowCurl,
    OpenApiExplorer,
    DiffOpenApi,
    CompareResponse,
    ShowHelp,
    Quit,
}

impl PaletteAction {
    pub const ALL: [(PaletteAction, &'static str); 22] = [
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
        (PaletteAction::OpenHistory, "Open Execution History (H)"),
        (
            PaletteAction::CopyResponseOrCurl,
            "Copy Response / cURL to Clipboard (y)",
        ),
        (
            PaletteAction::FormatJsonBody,
            "Format JSON Request Body (Ctrl+F)",
        ),
        (
            PaletteAction::FilterCollections,
            "Filter Collections Sidebar (/ in Collections)",
        ),
        (PaletteAction::CycleTheme, "Cycle Theme Dark/Light/ANSI (T)"),
        (
            PaletteAction::OpenExternalEditor,
            "Edit Body / Response in $EDITOR (e)",
        ),
        (PaletteAction::ShowCurl, "View cURL Command (c)"),
        (
            PaletteAction::OpenApiExplorer,
            "OpenAPI Explorer (Browse & Load Endpoints)",
        ),
        (
            PaletteAction::DiffOpenApi,
            "Diff OpenAPI Specs (Breaking / Non-Breaking)",
        ),
        (
            PaletteAction::CompareResponse,
            "Compare Response with History (Structural Diff)",
        ),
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
pub enum PendingAction {
    Quit,
    SwitchRequest {
        collection_idx: usize,
        request_idx: usize,
    },
    CloseTab,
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
    ConfirmUnsaved {
        action: PendingAction,
        request_name: String,
    },
    History {
        entries: Vec<HistoryEntry>,
        selected: usize,
        search: TextBuffer,
        searching: bool,
        detail_scroll: u16,
    },
    ApiDiff {
        old_path: TextBuffer,
        new_path: TextBuffer,
        active_field: usize,
        editing: bool,
        report: Option<xmres_core::openapi_diff::ApiDiffReport>,
        error: Option<String>,
        scroll: u16,
    },
    OpenApiExplorer {
        spec_path: TextBuffer,
        editing_path: bool,
        endpoints: Vec<RequestSpec>,
        selected: usize,
        filter: TextBuffer,
        filtering: bool,
        error: Option<String>,
    },
    ResponseCompare {
        title: String,
        report: xmres_core::diff::ResponseDiffReport,
        scroll: u16,
    },
    Help {
        scroll: u16,
    },
}

/// Single source of truth for one open project workspace (or Scratchpad).
#[derive(Debug)]
pub struct WorkspaceTab {
    pub root: PathBuf,
    pub project: ProjectConfig,
    pub environments: Vec<Environment>,
    pub active_env_idx: usize,
    pub collections: Vec<Collection>,
    pub collapsed_collections: HashSet<String>,
    pub collection_filter: TextBuffer,
    pub collection_filter_active: bool,
    pub selected_tree_idx: usize,
    pub collections_scroll_offset: usize,
    pub current_collection_idx: Option<usize>,
    pub current_request: RequestSpec,
    pub saved_snapshot: RequestSpec,
    pub url_buf: TextBuffer,
    pub body_kind: BodyKind,
    pub raw_content_type: String,
    pub body_buf: TextBuffer,
    pub body_scroll: u16,
    pub kv_state: KvTableState,
    pub auth_form: AuthFormState,
    pub auth_reveal_secret: bool,
    pub tests_selected: usize,
    pub tests_edit_buf: TextBuffer,
    pub request_tab: RequestTab,
    pub response_tab: ResponseTab,
    pub active_field: RequestField,
    pub last_result: Option<ExecutionResult>,
    pub last_secrets: Vec<String>,
    pub response_scroll: u16,
    pub response_hscroll: u16,
    pub response_wrap: bool,
    pub response_search_active: bool,
    pub response_search_buf: TextBuffer,
    pub response_search_query: String,
    pub response_search_match_idx: usize,
    pub is_loading: bool,
    pub loading_started: Option<Instant>,
    pub cancel_token: Option<CancellationToken>,
    pub response_cache: Option<CachedResponseView>,
    pub response_collapsed_paths: std::collections::BTreeSet<String>,
    pub chained_vars: BTreeMap<String, String>,
    pub http_client: HttpClient,
}

impl WorkspaceTab {
    pub fn new(
        root: PathBuf,
        project: ProjectConfig,
        environments: Vec<Environment>,
        collections: Vec<Collection>,
    ) -> Self {
        let http_client = HttpClient::from_options(&project.http).unwrap_or_default();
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

        // Select first request row (index 1 under first group header when collections exist).
        let selected_tree_idx = if initial_col_idx.is_some() { 1 } else { 0 };

        let mut tab = Self {
            root,
            project,
            environments,
            active_env_idx,
            collections,
            collapsed_collections: HashSet::new(),
            collection_filter: TextBuffer::default(),
            collection_filter_active: false,
            selected_tree_idx,
            collections_scroll_offset: 0,
            current_collection_idx: initial_col_idx,
            saved_snapshot: initial_req.clone(),
            url_buf: TextBuffer::from_text(&initial_req.url),
            current_request: initial_req,
            body_kind: BodyKind::None,
            raw_content_type: "text/plain".to_string(),
            body_buf: TextBuffer::default(),
            body_scroll: 0,
            kv_state: KvTableState::default(),
            auth_form: AuthFormState::default(),
            auth_reveal_secret: false,
            tests_selected: 0,
            tests_edit_buf: TextBuffer::default(),
            request_tab: RequestTab::Body,
            response_tab: ResponseTab::Body,
            active_field: RequestField::Url,
            last_result: None,
            last_secrets: Vec::new(),
            response_scroll: 0,
            response_hscroll: 0,
            response_wrap: true,
            response_search_active: false,
            response_search_buf: TextBuffer::default(),
            response_search_query: String::new(),
            response_search_match_idx: 0,
            is_loading: false,
            loading_started: None,
            cancel_token: None,
            response_cache: None,
            response_collapsed_paths: std::collections::BTreeSet::new(),
            chained_vars: BTreeMap::new(),
            http_client,
        };
        tab.sync_forms_from_request();
        tab
    }

    pub fn is_dirty(&self) -> bool {
        self.current_request != self.saved_snapshot
    }

    pub fn mark_saved(&mut self) {
        self.saved_snapshot = self.current_request.clone();
    }

    pub fn active_environment(&self) -> Option<&Environment> {
        self.environments.get(self.active_env_idx)
    }

    pub fn cycle_environment(&mut self) -> Option<String> {
        if self.environments.is_empty() {
            return None;
        }
        self.active_env_idx = (self.active_env_idx + 1) % self.environments.len();
        Some(self.environments[self.active_env_idx].name.clone())
    }

    pub fn total_request_count(&self) -> usize {
        self.collections.iter().map(|c| c.requests.len()).sum()
    }

    /// Builds the visible collapsible collection tree (filtered if `collection_filter` is non-empty).
    pub fn collection_tree_rows(&self) -> Vec<CollectionTreeRow> {
        let needle = self.collection_filter.as_str().trim().to_ascii_lowercase();
        let mut rows = Vec::new();

        for (c_idx, col) in self.collections.iter().enumerate() {
            let matching_reqs: Vec<(usize, &RequestSpec)> = col
                .requests
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    if needle.is_empty() {
                        true
                    } else {
                        r.name.to_ascii_lowercase().contains(&needle)
                            || r.url.to_ascii_lowercase().contains(&needle)
                            || r.method.as_str().to_ascii_lowercase().contains(&needle)
                            || col.name.to_ascii_lowercase().contains(&needle)
                    }
                })
                .collect();

            if !needle.is_empty() && matching_reqs.is_empty() {
                continue;
            }

            let collapsed = needle.is_empty() && self.collapsed_collections.contains(&col.id);
            rows.push(CollectionTreeRow::GroupHeader {
                collection_idx: c_idx,
                id: col.id.clone(),
                name: col.name.clone(),
                count: matching_reqs.len(),
                collapsed,
            });

            if !collapsed {
                for (r_idx, req) in matching_reqs {
                    rows.push(CollectionTreeRow::RequestItem {
                        collection_idx: c_idx,
                        request_idx: r_idx,
                        method: req.method,
                        name: req.name.clone(),
                        id: req.id.clone(),
                    });
                }
            }
        }

        rows
    }

    pub fn load_request_at(&mut self, collection_idx: usize, request_idx: usize) -> Option<String> {
        let req = self
            .collections
            .get(collection_idx)
            .and_then(|c| c.requests.get(request_idx))?
            .clone();
        let name = req.name.clone();
        self.current_collection_idx = Some(collection_idx);
        self.current_request = req.clone();
        self.saved_snapshot = req;
        self.sync_forms_from_request();
        self.response_cache = None;
        Some(name)
    }

    pub fn select_request_by_id(&mut self, req_id: &str) {
        let rows = self.collection_tree_rows();
        for (idx, row) in rows.iter().enumerate() {
            if let CollectionTreeRow::RequestItem {
                collection_idx,
                request_idx,
                id,
                ..
            } = row
                && id == req_id
            {
                self.selected_tree_idx = idx;
                self.load_request_at(*collection_idx, *request_idx);
                return;
            }
        }
    }

    pub fn sync_forms_from_request(&mut self) {
        self.url_buf.set_text(&self.current_request.url);
        match &self.current_request.body {
            RequestBody::None => {
                self.body_kind = BodyKind::None;
                self.body_buf.set_text("");
            }
            RequestBody::Json(s) => {
                self.body_kind = BodyKind::Json;
                self.body_buf.set_text(s);
            }
            RequestBody::Raw {
                content,
                content_type,
            } => {
                self.body_kind = BodyKind::Raw;
                self.raw_content_type = content_type
                    .clone()
                    .unwrap_or_else(|| "text/plain".to_string());
                self.body_buf.set_text(content);
            }
            RequestBody::FormUrlEncoded(items) => {
                self.body_kind = BodyKind::FormUrlEncoded;
                let text = items
                    .iter()
                    .filter(|kv| kv.enabled)
                    .map(|kv| format!("{}={}", kv.key, kv.value))
                    .collect::<Vec<_>>()
                    .join("\n");
                self.body_buf.set_text(text);
            }
            RequestBody::Multipart(fields) => {
                self.body_kind = BodyKind::Multipart;
                let text = fields
                    .iter()
                    .filter(|f| f.enabled)
                    .map(|f| {
                        let val = if f.is_file {
                            format!("@{}", f.value)
                        } else {
                            f.value.clone()
                        };
                        match &f.content_type {
                            Some(ct) if !ct.is_empty() => format!("{}={val};type={ct}", f.name),
                            _ => format!("{}={val}", f.name),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                self.body_buf.set_text(text);
            }
        }
        self.body_scroll = 0;
        self.auth_form = AuthFormState::from_config(&self.current_request.auth);
        self.kv_state.selected_row = 0;
        self.kv_state.scroll_offset = 0;
        self.tests_selected = 0;
    }

    pub fn apply_forms_to_request(&mut self) {
        self.current_request.url = self.url_buf.as_str().to_string();
        let body_str = self.body_buf.as_str();
        self.current_request.body = match self.body_kind {
            BodyKind::None => {
                if body_str.trim().is_empty() {
                    RequestBody::None
                } else {
                    self.body_kind = BodyKind::Json;
                    RequestBody::Json(body_str.to_string())
                }
            }
            BodyKind::Json => RequestBody::Json(body_str.to_string()),
            BodyKind::Raw => RequestBody::Raw {
                content: body_str.to_string(),
                content_type: Some(self.raw_content_type.clone()),
            },
            BodyKind::FormUrlEncoded => {
                let items = body_str
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(|line| {
                        if let Some((k, v)) = line.split_once('=') {
                            KeyValue::new(k.trim(), v.trim())
                        } else {
                            KeyValue::new(line.trim(), "")
                        }
                    })
                    .collect();
                RequestBody::FormUrlEncoded(items)
            }
            BodyKind::Multipart => {
                let fields = body_str
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(|line| {
                        let (name, rhs) = line
                            .split_once('=')
                            .map(|(k, v)| (k.trim(), v.trim()))
                            .unwrap_or((line.trim(), ""));
                        let (val_part, content_type) = if let Some((v, ct)) = rhs.split_once(";type=")
                        {
                            let ct = ct.trim();
                            (
                                v,
                                if ct.is_empty() {
                                    None
                                } else {
                                    Some(ct.to_string())
                                },
                            )
                        } else {
                            (rhs, None)
                        };
                        let (is_file, value) = if let Some(path) = val_part.strip_prefix('@') {
                            (true, path.to_string())
                        } else {
                            (false, val_part.to_string())
                        };
                        MultipartField {
                            name: name.to_string(),
                            value,
                            is_file,
                            content_type,
                            enabled: true,
                        }
                    })
                    .collect();
                RequestBody::Multipart(fields)
            }
        };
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

    pub fn curl_fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.current_request.method.as_str().hash(&mut h);
        self.current_request.url.hash(&mut h);
        self.current_request.headers.len().hash(&mut h);
        for kv in &self.current_request.headers {
            kv.key.hash(&mut h);
            kv.value.hash(&mut h);
            kv.enabled.hash(&mut h);
        }
        for kv in &self.current_request.query {
            kv.key.hash(&mut h);
            kv.value.hash(&mut h);
            kv.enabled.hash(&mut h);
        }
        format!("{:?}", self.current_request.auth).hash(&mut h);
        format!("{:?}", self.current_request.body).hash(&mut h);
        h.finish()
    }

    pub fn invalidate_response_cache(&mut self) {
        self.response_cache = None;
    }

    pub fn cancel_in_flight(&mut self) -> bool {
        if let Some(cancel) = self.cancel_token.take() {
            cancel.cancel();
            self.is_loading = false;
            self.loading_started = None;
            true
        } else {
            false
        }
    }
}

/// Top-level application state. `tabs` holds open projects; `scratchpad` is active when `tabs` is empty.
#[derive(Debug)]
pub struct AppState {
    pub tabs: Vec<WorkspaceTab>,
    pub active_tab_idx: usize,
    pub scratchpad: WorkspaceTab,

    pub theme_kind: ThemeKind,
    pub show_sidebar: bool,
    pub sidebar_pct: u16,
    pub request_pct: u16,
    pub focus: FocusPane,
    pub mode: InputMode,
    pub modal: ModalState,
    pub zoomed_pane: Option<FocusPane>,
    pub resize_drag: Option<ResizeDrag>,

    pub status_message: String,
    pub status_is_error: bool,
    pub palette_query: String,
    pub palette_selected: usize,
    pub var_ac_selected: usize,
    pub var_ac_dismissed: bool,
    pub layout: LayoutMap,
    pub pending_save_request: Option<RequestSpec>,
    pub pinned_history: Option<HistoryEntry>,
    pub should_quit: bool,
    pub dirty_render: bool,
    pub spinner_tick: usize,
}

impl AppState {
    pub fn new(
        project: ProjectConfig,
        environments: Vec<Environment>,
        collections: Vec<Collection>,
        project_loaded: bool,
    ) -> Self {
        let initial_tab = WorkspaceTab::new(PathBuf::new(), project, environments, collections);
        let (tabs, scratchpad) = if project_loaded {
            (
                vec![initial_tab],
                WorkspaceTab::new(PathBuf::new(), ProjectConfig::default(), vec![], vec![]),
            )
        } else {
            (Vec::new(), initial_tab)
        };

        Self {
            tabs,
            active_tab_idx: 0,
            scratchpad,
            theme_kind: ThemeKind::resolve_initial(None),
            show_sidebar: true,
            sidebar_pct: 25,
            request_pct: 46,
            focus: FocusPane::Request,
            mode: InputMode::Normal,
            modal: ModalState::None,
            zoomed_pane: None,
            resize_drag: None,
            status_message: String::new(),
            status_is_error: false,
            palette_query: String::new(),
            palette_selected: 0,
            var_ac_selected: 0,
            var_ac_dismissed: false,
            layout: LayoutMap::default(),
            pending_save_request: None,
            pinned_history: None,
            should_quit: false,
            dirty_render: true,
            spinner_tick: 0,
        }
    }

    pub fn theme(&self) -> Theme {
        self.theme_kind.theme()
    }

    pub fn project_loaded(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub fn tab(&self) -> &WorkspaceTab {
        if self.tabs.is_empty() {
            &self.scratchpad
        } else {
            let idx = self.active_tab_idx.min(self.tabs.len() - 1);
            &self.tabs[idx]
        }
    }

    pub fn tab_mut(&mut self) -> &mut WorkspaceTab {
        if self.tabs.is_empty() {
            &mut self.scratchpad
        } else {
            let idx = self.active_tab_idx.min(self.tabs.len() - 1);
            self.active_tab_idx = idx;
            &mut self.tabs[idx]
        }
    }

    pub fn any_tab_loading(&self) -> bool {
        self.scratchpad.is_loading || self.tabs.iter().any(|t| t.is_loading)
    }

    pub fn any_tab_dirty(&self) -> bool {
        if self.tabs.is_empty() {
            self.scratchpad.is_dirty()
        } else {
            self.tabs.iter().any(|t| t.is_dirty())
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = msg.into();
        self.status_is_error = false;
        self.dirty_render = true;
    }

    pub fn set_error_status(&mut self, msg: impl Into<String>) {
        self.status_message = msg.into();
        self.status_is_error = true;
        self.dirty_render = true;
    }

    pub fn open_or_switch_project(
        &mut self,
        root: PathBuf,
        project: ProjectConfig,
        environments: Vec<Environment>,
        collections: Vec<Collection>,
    ) {
        let canonical = std::fs::canonicalize(&root).unwrap_or(root);
        if let Some(existing_idx) = self.tabs.iter().position(|t| t.root == canonical) {
            self.active_tab_idx = existing_idx;
            self.mode = InputMode::Normal;
            let name = self.tabs[existing_idx].project.name.clone();
            self.set_status(format!("Switched to `{name}`"));
            return;
        }

        let name = project.name.clone();
        let tab = WorkspaceTab::new(canonical, project, environments, collections);
        self.tabs.push(tab);
        self.active_tab_idx = self.tabs.len() - 1;
        self.mode = InputMode::Normal;
        self.set_status(format!("Opened `{name}`"));
    }

    pub fn switch_project_tab(&mut self, idx: usize) {
        if idx < self.tabs.len() && idx != self.active_tab_idx {
            self.active_tab_idx = idx;
            self.mode = InputMode::Normal;
            let name = self.tabs[idx].project.name.clone();
            self.set_status(format!("Tab: {name}"));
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
            return false;
        }
        let mut removed = self.tabs.remove(self.active_tab_idx);
        removed.cancel_in_flight();
        if self.tabs.is_empty() {
            self.active_tab_idx = 0;
            return false;
        }
        self.active_tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
        let name = self.tabs[self.active_tab_idx].project.name.clone();
        self.set_status(format!("Closed tab • Active: {name}"));
        true
    }

    pub fn enter_scratchpad(&mut self) {
        self.modal = ModalState::None;
        self.show_sidebar = false;
        self.focus = FocusPane::Request;
        let tab = self.tab_mut();
        tab.active_field = RequestField::Url;
        if tab.url_buf.as_str() == "{{base_url}}" {
            tab.url_buf.set_text("");
            tab.current_request.url.clear();
            tab.saved_snapshot = tab.current_request.clone();
        }
        self.set_status("Scratchpad mode (no project) — press 's' to save to a project");
    }

    pub fn active_insert_buffer(&self) -> Option<&TextBuffer> {
        if self.mode != InputMode::Insert {
            return None;
        }
        let tab = self.tab();
        if tab.active_field == RequestField::Url {
            return Some(&tab.url_buf);
        }
        match tab.request_tab {
            RequestTab::Body => Some(&tab.body_buf),
            RequestTab::Headers | RequestTab::Query => Some(&tab.kv_state.edit_buf),
            RequestTab::Auth => tab.auth_form.active_buffer(),
            RequestTab::Tests => Some(&tab.tests_edit_buf),
        }
    }

    pub fn active_insert_buffer_mut(&mut self) -> Option<&mut TextBuffer> {
        if self.mode != InputMode::Insert {
            return None;
        }
        let tab = self.tab_mut();
        if tab.active_field == RequestField::Url {
            return Some(&mut tab.url_buf);
        }
        match tab.request_tab {
            RequestTab::Body => Some(&mut tab.body_buf),
            RequestTab::Headers | RequestTab::Query => Some(&mut tab.kv_state.edit_buf),
            RequestTab::Auth => tab.auth_form.active_buffer_mut(),
            RequestTab::Tests => Some(&mut tab.tests_edit_buf),
        }
    }

    pub fn var_autocomplete_candidates(&self) -> Option<VarAutocompleteCandidates> {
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
        let env = self.tab().active_environment()?;
        let query = after.trim_start();
        let needle = query.strip_prefix("env.").unwrap_or(query).to_lowercase();

        let items: Vec<(bool, String, String)> = sorted_env_entries(env)
            .into_iter()
            .filter(|(_, k, _)| needle.is_empty() || k.to_lowercase().contains(&needle))
            .collect();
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
            buf.insert_str(&insert_text, false);
            self.var_ac_selected = 0;
            self.var_ac_dismissed = false;
            true
        } else {
            false
        }
    }

    pub fn open_env_manager(&mut self) {
        let env_len = self.tab().environments.len();
        let env_selected = if env_len == 0 {
            0
        } else {
            self.tab().active_env_idx.min(env_len - 1)
        };
        self.modal = ModalState::EnvManager {
            env_selected,
            entry_selected: 0,
            focus: EnvManagerFocus::EnvList,
            sub_modal: EnvManagerSubModal::None,
            error: None,
        };
    }

    pub fn open_project_picker(&mut self, cwd: PathBuf, recent: Vec<RecentProject>, allow_dismiss: bool) {
        let view = if recent.is_empty() {
            PickerView::Browse
        } else {
            PickerView::Recent
        };
        self.modal = ModalState::ProjectPicker {
            cwd: cwd.clone(),
            browse_dir: cwd.clone(),
            dir_entries: load_dir_entries(&cwd),
            dir_selected: 0,
            path_input: TextBuffer::from_text(cwd.display().to_string()),
            recent,
            recent_selected: 0,
            view,
            editing: false,
            error: None,
            allow_dismiss,
        };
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

pub type EnvEntry = (bool, String, String);
pub type VarAutocompleteCandidates = (String, Vec<EnvEntry>);
pub fn sorted_env_entries(env: &Environment) -> Vec<(bool, String, String)> {
    let mut items: Vec<(bool, String, String)> = env
        .variables
        .iter()
        .map(|(k, v)| (false, k.clone(), v.clone()))
        .chain(
            env.secrets
                .iter()
                .map(|(k, r)| (true, k.clone(), format!("•••• ({:?})", r.source))),
        )
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_environment_preserves_body_types_and_tracks_dirty_state() {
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
        assert!(!state.tab().is_dirty());

        let next = state.tab_mut().cycle_environment();
        assert_eq!(next.as_deref(), Some("staging"));
        assert_eq!(state.tab().active_environment().unwrap().name, "staging");

        state.tab_mut().body_kind = BodyKind::Raw;
        state.tab_mut().raw_content_type = "text/xml".into();
        state.tab_mut().body_buf.set_text("<ok/>");
        state.tab_mut().apply_forms_to_request();
        assert_eq!(
            state.tab().current_request.body,
            RequestBody::Raw {
                content: "<ok/>".into(),
                content_type: Some("text/xml".into()),
            }
        );
        assert!(state.tab().is_dirty());

        state.tab_mut().mark_saved();
        assert!(!state.tab().is_dirty());
    }
}
