use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xmres_app::WorkspaceService;
use xmres_core::extract::extract_all;
use xmres_core::{
    Collection, Environment, ExecutionResult, ProjectConfig, testing::evaluate_assertions,
};
use xmres_http_client::HttpClient;
use xmres_secrets::mask_secrets;
use xmres_storage::history::HistoryStore;
use xmres_storage::recent::RecentProjectsStore;

use crate::clipboard::copy_to_clipboard;
use crate::editor::edit_in_external_editor;
use crate::state::{
    AppState, BodyKind, CollectionTreeRow, FocusPane, InputMode, ModalState, PaletteAction,
    PendingAction, RequestField, ResponseTab,
};
use crate::text_edit::TextBuffer;
use crate::views::response::{ensure_response_cache, response_plain_text_cached};

pub enum AsyncEvent {
    RequestFinished {
        project_root: PathBuf,
        result: ExecutionResult,
        secrets: Vec<String>,
        extracted: BTreeMap<String, String>,
    },
}

pub type LoadedProject = (ProjectConfig, Vec<Environment>, Vec<Collection>);

pub struct RuntimeCtx {
    pub service: WorkspaceService,
    pub recent_store: RecentProjectsStore,
}

impl RuntimeCtx {
    pub fn open_dir(root: &Path) -> Result<(Self, Option<LoadedProject>)> {
        let service = WorkspaceService::new(root);
        let recent_store = RecentProjectsStore::default_location();

        if service.store().is_initialized() {
            let project = service.store().load_project()?;
            let environments = service.store().list_environments()?;
            let collections = service.store().list_collections()?;
            let _ = recent_store.record(&project.name, service.store().root());
            Ok((
                Self {
                    service,
                    recent_store,
                },
                Some((project, environments, collections)),
            ))
        } else {
            Ok((
                Self {
                    service,
                    recent_store,
                },
                None,
            ))
        }
    }

    pub fn sync_to_root(&mut self, root: &Path) {
        if !root.as_os_str().is_empty() {
            self.service = WorkspaceService::new(root);
        }
    }
}

pub fn ensure_default_collection(state: &mut AppState) -> usize {
    let tab = state.tab_mut();
    if tab.collections.is_empty() {
        tab.collections.push(Collection {
            id: "default".to_string(),
            name: "Default".to_string(),
            description: None,
            requests: Vec::new(),
        });
    }
    tab.current_collection_idx
        .filter(|&i| i < tab.collections.len())
        .unwrap_or(0)
}

pub fn finish_open_project(state: &mut AppState, runtime: &mut RuntimeCtx) -> Result<()> {
    let proj = runtime.service.store().load_project()?;
    let envs = runtime.service.store().list_environments()?;
    let cols = runtime.service.store().list_collections()?;
    state.open_or_switch_project(runtime.service.root().to_path_buf(), proj, envs, cols);
    state.modal = ModalState::None;

    if let Some(mut req) = state.pending_save_request.take() {
        if req.id == "new-request" {
            let count = state.tab().total_request_count() + 1;
            req.id = format!("req-{count}");
            req.name = format!("Request {count}");
        }
        let c_idx = ensure_default_collection(state);
        let col_name = {
            let col = &mut state.tab_mut().collections[c_idx];
            col.requests.push(req.clone());
            runtime.service.store().save_collection(col)?;
            col.name.clone()
        };
        let req_name = req.name.clone();
        let tab = state.tab_mut();
        tab.current_collection_idx = Some(c_idx);
        tab.current_request = req.clone();
        tab.saved_snapshot = req;
        tab.sync_forms_from_request();
        state.set_status(format!("Saved `{req_name}` to `{col_name}`"));
    }
    Ok(())
}

pub fn try_open_project(chosen_path: &Path, runtime: &mut RuntimeCtx) -> Result<Option<String>> {
    match RuntimeCtx::open_dir(chosen_path) {
        Ok((new_rt, Some(_))) => {
            *runtime = new_rt;
            Ok(None)
        }
        Ok((_, None)) => Ok(Some(format!(
            "No .xmres/project.yaml at `{}` (press Ctrl+N to init)",
            chosen_path.display()
        ))),
        Err(e) => Ok(Some(e.to_string())),
    }
}

pub fn save_active_request(state: &mut AppState, runtime: &mut RuntimeCtx) -> Result<bool> {
    state.tab_mut().apply_forms_to_request();
    if !state.project_loaded() {
        state.pending_save_request = Some(state.tab().current_request.clone());
        let cwd = std::env::current_dir().unwrap_or_else(|_| runtime.service.root().to_path_buf());
        let recent = runtime.recent_store.list();
        state.open_project_picker(cwd, recent, true);
        return Ok(false);
    }

    let c_idx = ensure_default_collection(state);
    let req_name = {
        let tab = state.tab_mut();
        let req = tab.current_request.clone();
        let col = &mut tab.collections[c_idx];
        if let Some(existing) = col.requests.iter_mut().find(|r| r.id == req.id) {
            *existing = req.clone();
        } else {
            col.requests.push(req.clone());
        }
        runtime.service.store().save_collection(col)?;
        tab.current_collection_idx = Some(c_idx);
        tab.mark_saved();
        req.name
    };
    state.set_status(format!("Saved `{req_name}`"));
    Ok(true)
}

pub fn perform_pending_action(
    action: PendingAction,
    state: &mut AppState,
    runtime: &mut RuntimeCtx,
) {
    match action {
        PendingAction::Quit => state.should_quit = true,
        PendingAction::SwitchRequest {
            collection_idx,
            request_idx,
        } => {
            if let Some(name) = state.tab_mut().load_request_at(collection_idx, request_idx) {
                state.set_status(format!("Loaded `{name}`"));
            }
        }
        PendingAction::CloseTab => {
            if state.close_active_project_tab() {
                let root = state.tab().root.clone();
                runtime.sync_to_root(&root);
            } else {
                let cwd = std::env::current_dir()
                    .unwrap_or_else(|_| runtime.service.root().to_path_buf());
                let recent = runtime.recent_store.list();
                state.open_project_picker(cwd, recent, false);
            }
        }
    }
}

pub fn request_load_or_confirm_unsaved(
    collection_idx: usize,
    request_idx: usize,
    state: &mut AppState,
) {
    let tab = state.tab();
    let already_loaded = tab.current_collection_idx == Some(collection_idx)
        && tab
            .collections
            .get(collection_idx)
            .and_then(|c| c.requests.get(request_idx))
            .is_some_and(|r| r.id == tab.current_request.id);
    if already_loaded {
        return;
    }

    if state.tab().is_dirty() {
        let req_name = state.tab().current_request.name.clone();
        state.modal = ModalState::ConfirmUnsaved {
            action: PendingAction::SwitchRequest {
                collection_idx,
                request_idx,
            },
            request_name: req_name,
        };
    } else if let Some(name) = state.tab_mut().load_request_at(collection_idx, request_idx) {
        state.set_status(format!("Loaded `{name}`"));
    }
}

pub fn selected_tree_request(state: &AppState) -> Option<(usize, usize, String)> {
    let rows = state.tab().collection_tree_rows();
    match rows.get(state.tab().selected_tree_idx) {
        Some(CollectionTreeRow::RequestItem {
            collection_idx,
            request_idx,
            name,
            ..
        }) => Some((*collection_idx, *request_idx, name.clone())),
        _ => None,
    }
}

pub fn open_history_modal(state: &mut AppState, runtime: &RuntimeCtx) {
    let db_path = runtime.service.store().history_db_path();
    let entries = HistoryStore::open(&db_path)
        .and_then(|h| h.list_recent(100))
        .unwrap_or_default();
    state.modal = ModalState::History {
        entries,
        selected: 0,
        search: TextBuffer::default(),
        searching: false,
        detail_scroll: 0,
    };
}

pub fn jump_to_response_match(state: &mut AppState) {
    let theme = state.theme();
    let tab = state.tab_mut();
    if tab.response_search_query.is_empty() {
        return;
    }
    ensure_response_cache(tab, &theme);
    let Some(cache) = tab.response_cache.as_ref() else {
        return;
    };
    if !cache.match_lines.is_empty() {
        let idx = tab.response_search_match_idx % cache.match_lines.len();
        tab.response_search_match_idx = idx;
        let line = cache.match_lines[idx].saturating_sub(2);
        tab.response_scroll = line.min(u16::MAX as usize) as u16;
    }
}

pub fn execute_action(
    action: PaletteAction,
    terminal: Option<&mut Terminal<CrosstermBackend<io::Stdout>>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> Result<()> {
    match action {
        PaletteAction::Quit => {
            if state.any_tab_dirty() {
                let req_name = state.tab().current_request.name.clone();
                state.modal = ModalState::ConfirmUnsaved {
                    action: PendingAction::Quit,
                    request_name: req_name,
                };
            } else {
                state.should_quit = true;
            }
        }
        PaletteAction::ShowHelp => {
            state.modal = ModalState::Help { scroll: 0 };
        }
        PaletteAction::DiffOpenApi => {
            let default_old = state
                .tab()
                .project
                .openapi_spec
                .clone()
                .unwrap_or_default();
            state.modal = ModalState::ApiDiff {
                old_path: TextBuffer::from_text(&default_old),
                new_path: TextBuffer::default(),
                active_field: if default_old.is_empty() { 0 } else { 1 },
                editing: true,
                report: None,
                error: None,
                scroll: 0,
            };
        }
        PaletteAction::OpenApiExplorer => {
            let default_spec = state
                .tab()
                .project
                .openapi_spec
                .clone()
                .unwrap_or_default();
            let mut endpoints = Vec::new();
            let mut error = None;
            let mut editing_path = default_spec.trim().is_empty();
            if !editing_path {
                let p = std::path::PathBuf::from(default_spec.trim());
                let full = if p.is_absolute() {
                    p
                } else {
                    runtime.service.root().join(p)
                };
                match std::fs::read_to_string(&full)
                    .map_err(|e| format!("{}: {e}", full.display()))
                    .and_then(|raw| {
                        xmres_core::openapi::import_openapi(&raw, "explorer")
                            .map_err(|e| e.to_string())
                    }) {
                    Ok(col) => endpoints = col.requests,
                    Err(e) => {
                        error = Some(e);
                        editing_path = true;
                    }
                }
            }
            state.modal = ModalState::OpenApiExplorer {
                spec_path: TextBuffer::from_text(&default_spec),
                editing_path,
                endpoints,
                selected: 0,
                filter: TextBuffer::default(),
                filtering: false,
                error,
            };
        }
        PaletteAction::CompareResponse => {
            execute_action(PaletteAction::OpenHistory, terminal, state, client, runtime, tx)?;
        }
        PaletteAction::ToggleSidebar => {
            state.show_sidebar = !state.show_sidebar;
            if !state.show_sidebar && state.focus == FocusPane::Collections {
                state.focus = FocusPane::Request;
            }
        }
        PaletteAction::OpenProject => {
            let cwd = if state.project_loaded() {
                runtime.service.root().to_path_buf()
            } else {
                std::env::current_dir().unwrap_or_else(|_| runtime.service.root().to_path_buf())
            };
            let recent = runtime.recent_store.list();
            state.open_project_picker(cwd, recent, state.project_loaded());
        }
        PaletteAction::ManageEnvironments => state.open_env_manager(),
        PaletteAction::CycleEnvironment => {
            if let Some(name) = state.tab_mut().cycle_environment() {
                state.set_status(format!("Env: {name}"));
            }
        }
        PaletteAction::OpenHistory => open_history_modal(state, runtime),
        PaletteAction::CycleTheme => {
            state.theme_kind = state.theme_kind.next();
            state.tab_mut().invalidate_response_cache();
            state.set_status(format!("Theme: {}", state.theme_kind.label()));
        }
        PaletteAction::FilterCollections => {
            state.show_sidebar = true;
            state.focus = FocusPane::Collections;
            state.tab_mut().collection_filter_active = true;
        }
        PaletteAction::CopyResponseOrCurl => {
            let theme = state.theme();
            let (txt, _) = response_plain_text_cached(state.tab_mut(), &theme);
            match copy_to_clipboard(&txt) {
                Ok(dest) => state.set_status(format!(
                    "Copied {} ({} chars) to {dest}",
                    state.tab().response_tab.title(),
                    txt.chars().count()
                )),
                Err(e) => state.set_error_status(format!("Copy failed: {e}")),
            }
        }
        PaletteAction::FormatJsonBody => {
            let raw = state.tab().body_buf.as_str().trim().to_string();
            if raw.is_empty() {
                state.set_status("Body is empty");
                return Ok(());
            }
            match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(val) => {
                    if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                        let tab = state.tab_mut();
                        tab.body_kind = BodyKind::Json;
                        tab.body_buf.replace_all_undoable(pretty);
                        tab.apply_forms_to_request();
                        state.set_status("Formatted JSON body (Ctrl+Z to undo)");
                    }
                }
                Err(e) => {
                    state.set_error_status(format!("Invalid JSON: {e}"));
                }
            }
        }
        PaletteAction::ShowCurl => {
            state.tab_mut().response_tab = ResponseTab::Curl;
            state.tab_mut().invalidate_response_cache();
            state.focus = FocusPane::Response;
        }
        PaletteAction::NewRequest => {
            let default_col = state
                .tab()
                .collections
                .first()
                .map(|c| c.id.clone())
                .unwrap_or_else(|| "default".to_string());
            let count = state.tab().total_request_count() + 1;
            state.modal = ModalState::NewRequest {
                name: TextBuffer::from_text(format!("Request {count}")),
                collection: TextBuffer::from_text(default_col),
                active_field: 0,
            };
        }
        PaletteAction::RenameRequest => {
            if let Some((c_idx, r_idx, name)) = selected_tree_request(state) {
                state.modal = ModalState::RenameRequest {
                    collection_idx: c_idx,
                    request_idx: r_idx,
                    name: TextBuffer::from_text(name),
                };
            }
        }
        PaletteAction::DeleteRequest => {
            if let Some((c_idx, r_idx, label)) = selected_tree_request(state) {
                state.modal = ModalState::ConfirmDelete {
                    collection_idx: c_idx,
                    request_idx: r_idx,
                    label,
                };
            }
        }
        PaletteAction::SaveRequest => {
            save_active_request(state, runtime)?;
        }
        PaletteAction::OpenExternalEditor => {
            let Some(term) = terminal else {
                return Ok(());
            };
            let is_response = state.focus == FocusPane::Response;
            let theme = state.theme();
            let (content, ext) = if is_response {
                response_plain_text_cached(state.tab_mut(), &theme)
            } else {
                (
                    state.tab().body_buf.as_str().to_string(),
                    state.tab().body_kind.editor_extension(),
                )
            };

            let restore_kbd = crate::is_keyboard_enhancement_active();
            let _ = crate::pop_keyboard_enhancement(term.backend_mut());
            disable_raw_mode()?;
            execute!(
                term.backend_mut(),
                LeaveAlternateScreen,
                DisableMouseCapture,
                DisableBracketedPaste
            )?;
            let edited = edit_in_external_editor(&content, ext);
            enable_raw_mode()?;
            execute!(
                term.backend_mut(),
                EnterAlternateScreen,
                EnableMouseCapture,
                EnableBracketedPaste
            )?;
            if restore_kbd {
                let _ = crate::push_keyboard_enhancement(term.backend_mut());
            }
            term.clear()?;

            match edited {
                Ok(updated) => {
                    if is_response {
                        state.set_status("Closed response in $EDITOR");
                    } else {
                        let tab = state.tab_mut();
                        if tab.body_kind == BodyKind::None && !updated.trim().is_empty() {
                            tab.body_kind = BodyKind::Json;
                        }
                        tab.body_buf.replace_all_undoable(updated);
                        tab.apply_forms_to_request();
                        state.set_status("Updated body from $EDITOR");
                    }
                }
                Err(e) => {
                    state.set_error_status(format!("Editor error: {e}"));
                }
            }
        }
        PaletteAction::CancelRequest => {
            if state.tab_mut().cancel_in_flight() {
                state.set_status("Cancelled request");
            }
        }
        PaletteAction::SendRequest => {
            state.tab_mut().apply_forms_to_request();
            let env_name = state
                .tab()
                .active_environment()
                .map(|e| e.name.clone());

            let mut resolved_env = match runtime
                .service
                .build_variable_context(env_name.as_deref(), false)
            {
                Ok(r) => r,
                Err(e) => {
                    state.set_error_status(format!("Environment error: {e}"));
                    return Ok(());
                }
            };

            // Merge live chained variables extracted from earlier responses in this workspace tab.
            resolved_env.ctx.extend(state.tab().chained_vars.clone());

            let resolved = match resolved_env.ctx.resolve_request(&state.tab().current_request) {
                Ok(r) => r,
                Err(e) => {
                    let msg = e.to_string();
                    let env_label = env_name.as_deref().unwrap_or("default");
                    let hinted = resolved_env.missing_secrets.iter().find(|k| {
                        msg.contains(&format!("{{{{{k}}}}}"))
                            || msg.contains(&format!("{{{{env.{k}}}}}"))
                    });
                    if let Some(k) = hinted {
                        state.set_error_status(format!(
                            "Secret `{k}` in `{env_label}` has no value — press E to set it"
                        ));
                    } else {
                        state.set_error_status(format!("Variable error: {msg}"));
                    }
                    return Ok(());
                }
            };

            let secret_refs: Vec<&str> = resolved_env
                .secret_values
                .iter()
                .map(String::as_str)
                .collect();
            let masked_url = mask_secrets(&resolved.url, &secret_refs);

            let project_loaded = state.project_loaded();
            let tab = state.tab_mut();
            tab.cancel_in_flight();
            let cancel = CancellationToken::new();
            tab.cancel_token = Some(cancel.clone());
            tab.is_loading = true;
            tab.loading_started = Some(Instant::now());

            let timeout_ms = tab.project.timeout_ms;
            let project_root = tab.root.clone();
            let resolved_tests = resolved.tests.clone();
            let extract_rules = tab.current_request.extract.clone();
            let tab_client = if project_loaded {
                tab.http_client.clone()
            } else {
                client.clone()
            };
            let secrets = resolved_env.secret_values;

            state.set_status(format!("Sending {} {}...", resolved.method, masked_url));

            let tx = tx.clone();

            tokio::spawn(async move {
                let mut result = tab_client.execute(&resolved, timeout_ms, cancel).await;
                result.assertions = evaluate_assertions(&resolved_tests, result.response.as_ref());
                let extracted = result
                    .response
                    .as_ref()
                    .map(|resp| extract_all(&extract_rules, resp))
                    .unwrap_or_default();

                // Record history off the UI thread.
                if !project_root.as_os_str().is_empty() {
                    let db_path = xmres_storage::ProjectStore::new(&project_root).history_db_path();
                    let res_clone = result.clone();
                    let sec_clone = secrets.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Ok(history) = HistoryStore::open(&db_path) {
                            let s_refs: Vec<&str> = sec_clone.iter().map(String::as_str).collect();
                            let _ = history.record(&res_clone, &s_refs);
                        }
                    })
                    .await;
                }

                let _ = tx.send(AsyncEvent::RequestFinished {
                    project_root,
                    result,
                    secrets,
                    extracted,
                });
            });
        }
    }

    Ok(())
}

pub fn load_history_entry_into_editor(
    entry: &xmres_storage::history::HistoryEntry,
    state: &mut AppState,
) {
    // If entry matches an existing request in collections, load it; otherwise load URL & method directly.
    if let Some(req_id) = &entry.request_id {
        let found = state.tab().collections.iter().enumerate().find_map(|(c_i, col)| {
            col.requests
                .iter()
                .position(|r| &r.id == req_id)
                .map(|r_i| (c_i, r_i))
        });
        if let Some((c_idx, r_idx)) = found {
            state.tab_mut().load_request_at(c_idx, r_idx);
            state.set_status(format!("Loaded `{}` from history", entry.request_name));
            return;
        }
    }

    let tab = state.tab_mut();
    if let Ok(method) = entry.method.parse() {
        tab.current_request.method = method;
    }
    tab.current_request.url = entry.resolved_url.clone();
    tab.url_buf.set_text(&entry.resolved_url);
    tab.invalidate_response_cache();
    state.set_status(format!("Loaded {} {} from history", entry.method, entry.resolved_url));
}

pub fn reset_tab_after_load(state: &mut AppState, root: &Path) {
    let tab = state.tab_mut();
    tab.root = root.to_path_buf();
    tab.response_cache = None;
}

pub fn make_slug(name: &str) -> String {
    let raw: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = raw.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "request".to_string()
    } else {
        trimmed
    }
}

pub fn ensure_tab_request_focus(state: &mut AppState) {
    state.focus = FocusPane::Request;
    state.mode = InputMode::Normal;
    state.tab_mut().active_field = RequestField::Url;
}
