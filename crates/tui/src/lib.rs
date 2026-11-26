//! Terminal UI frontend for `xmres`.

pub mod editor;
pub mod json_hl;
pub mod state;
pub mod text_edit;
pub mod ui;

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xmres_core::{
    Collection, ExecutionResult, ProjectConfig, RequestSpec, VariableContext,
    testing::evaluate_assertions,
};
use xmres_http_client::HttpClient;
use xmres_secrets::{CompositeSecretStore, SecretStore};
use xmres_storage::recent::RecentProjectsStore;
use xmres_storage::{ProjectStore, history::HistoryStore};

use crate::editor::edit_in_external_editor;
use crate::state::{
    AppState, FocusPane, InputMode, ModalState, PaletteAction, RequestField, RequestTab,
};
use crate::text_edit::TextBuffer;

enum AsyncEvent {
    RequestFinished {
        result: ExecutionResult,
        secrets: Vec<String>,
    },
}

struct RuntimeCtx {
    store: ProjectStore,
    secret_store: CompositeSecretStore,
    history_store: Option<HistoryStore>,
    recent_store: RecentProjectsStore,
}

type LoadedProject = (ProjectConfig, Vec<xmres_core::Environment>, Vec<Collection>);

impl RuntimeCtx {
    fn open_dir(root: &Path) -> Result<(Self, Option<LoadedProject>)> {
        let store = ProjectStore::new(root);
        let secret_store = CompositeSecretStore::new(store.xmres_dir());
        let recent_store = RecentProjectsStore::default_location();

        if store.is_initialized() {
            let project = store.load_project()?;
            let environments = store.list_environments()?;
            let collections = store.list_collections()?;
            let history_store = HistoryStore::open(&store.history_db_path()).ok();
            let _ = recent_store.record(&project.name, store.root());
            let ctx = Self {
                store,
                secret_store,
                history_store,
                recent_store,
            };
            Ok((ctx, Some((project, environments, collections))))
        } else {
            let ctx = Self {
                store,
                secret_store,
                history_store: None,
                recent_store,
            };
            Ok((ctx, None))
        }
    }
}

pub async fn run(initial_path: Option<PathBuf>) -> Result<()> {
    let target_dir = match initial_path {
        Some(p) => p,
        None => std::env::current_dir()?,
    };

    let (mut runtime, loaded) = RuntimeCtx::open_dir(&target_dir)?;
    let mut state = match loaded {
        Some((proj, envs, cols)) => AppState::new(proj, envs, cols, true),
        None => {
            let mut st = AppState::new(ProjectConfig::default(), vec![], vec![], false);
            st.modal = ModalState::ProjectPicker {
                cwd: target_dir.clone(),
                path_input: TextBuffer::from_text(target_dir.display().to_string()),
                recent: runtime.recent_store.list(),
                selected: 0,
                focus_input: false,
                error: None,
                allow_dismiss: false,
            };
            st
        }
    };

    let client = HttpClient::new();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = run_event_loop(&mut terminal, &mut state, &client, &mut runtime).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
) -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<AsyncEvent>();
    let mut active_cancel: Option<CancellationToken> = None;

    while !state.should_quit {
        terminal.draw(|f| ui::draw(f, state))?;

        while let Ok(ev) = rx.try_recv() {
            match ev {
                AsyncEvent::RequestFinished { result, secrets } => {
                    if let Some(h) = &runtime.history_store {
                        let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
                        let _ = h.record(&result, &secret_refs);
                    }
                    state.is_loading = false;
                    active_cancel = None;
                    state.response_scroll = 0;
                    state.status_message = if let Some(err) = &result.error {
                        format!("Error: {err}")
                    } else if let Some(resp) = &result.response {
                        format!(
                            "Completed {} {} in {}ms",
                            resp.status, resp.status_text, resp.duration_ms
                        )
                    } else {
                        "Completed".to_string()
                    };
                    state.last_result = Some(result);
                }
            }
        }

        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
        {
            handle_key(
                key,
                terminal,
                state,
                client,
                runtime,
                &tx,
                &mut active_cancel,
            )?;
        }
    }

    Ok(())
}

fn handle_key(
    key: KeyEvent,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
    active_cancel: &mut Option<CancellationToken>,
) -> Result<()> {
    if !matches!(state.modal, ModalState::None) {
        return handle_modal_key(key, state, runtime);
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
        state.mode = InputMode::CommandPalette;
        state.palette_query.clear();
        state.palette_selected = 0;
        return Ok(());
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
        return execute_action(
            PaletteAction::SaveRequest,
            terminal,
            state,
            client,
            runtime,
            tx,
            active_cancel,
        );
    }

    match state.mode {
        InputMode::CommandPalette => match key.code {
            KeyCode::Esc => state.mode = InputMode::Normal,
            KeyCode::Up => {
                state.palette_selected = state.palette_selected.saturating_sub(1);
            }
            KeyCode::Down => {
                let len = state.filtered_palette_actions().len();
                if state.palette_selected + 1 < len {
                    state.palette_selected += 1;
                }
            }
            KeyCode::Backspace => {
                state.palette_query.pop();
                state.palette_selected = 0;
            }
            KeyCode::Char(c) => {
                state.palette_query.push(c);
                state.palette_selected = 0;
            }
            KeyCode::Enter => {
                let actions = state.filtered_palette_actions();
                if let Some((action, _)) = actions.get(state.palette_selected).copied() {
                    state.mode = InputMode::Normal;
                    execute_action(action, terminal, state, client, runtime, tx, active_cancel)?;
                }
            }
            _ => {}
        },
        InputMode::Insert => {
            let buf = match state.active_field {
                RequestField::Url => &mut state.url_buf,
                RequestField::BodyOrTabText => &mut state.tab_editor_buf,
            };
            match key.code {
                KeyCode::Esc => {
                    state.apply_tab_buffer_to_request();
                    state.mode = InputMode::Normal;
                }
                KeyCode::Enter => {
                    if state.active_field == RequestField::Url {
                        state.apply_tab_buffer_to_request();
                        state.mode = InputMode::Normal;
                    } else {
                        buf.insert_char('\n');
                        state.apply_tab_buffer_to_request();
                    }
                }
                KeyCode::Left => buf.move_left(),
                KeyCode::Right => buf.move_right(),
                KeyCode::Up if state.active_field == RequestField::BodyOrTabText => buf.move_up(),
                KeyCode::Down if state.active_field == RequestField::BodyOrTabText => {
                    buf.move_down()
                }
                KeyCode::Home => buf.move_home(),
                KeyCode::End => buf.move_end(),
                KeyCode::Backspace => {
                    buf.backspace();
                    state.apply_tab_buffer_to_request();
                }
                KeyCode::Delete => {
                    buf.delete();
                    state.apply_tab_buffer_to_request();
                }
                KeyCode::Char(c) => {
                    buf.insert_char(c);
                    state.apply_tab_buffer_to_request();
                }
                _ => {}
            }
        }
        InputMode::Normal => match key.code {
            KeyCode::Char('q') => state.should_quit = true,
            KeyCode::Char('1') => state.focus = FocusPane::Collections,
            KeyCode::Char('2') => state.focus = FocusPane::Request,
            KeyCode::Char('3') => state.focus = FocusPane::Response,
            KeyCode::Tab => match state.focus {
                FocusPane::Request => switch_request_tab(state, state.request_tab.next()),
                FocusPane::Response => state.response_tab = state.response_tab.next(),
                FocusPane::Collections => {}
            },
            KeyCode::BackTab => match state.focus {
                FocusPane::Request => switch_request_tab(state, state.request_tab.prev()),
                FocusPane::Response => state.response_tab = state.response_tab.prev(),
                FocusPane::Collections => {}
            },
            KeyCode::Char('o') => {
                execute_action(
                    PaletteAction::OpenProject,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Char('?') => {
                state.modal = ModalState::Help;
            }
            KeyCode::Char('r') => {
                execute_action(
                    PaletteAction::SendRequest,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Esc => {
                if let Some(cancel) = active_cancel.take() {
                    cancel.cancel();
                    state.is_loading = false;
                    state.status_message = "Cancelling request...".to_string();
                }
            }
            KeyCode::Char('m') => {
                state.current_request.method = state.current_request.method.next();
            }
            KeyCode::Char('E') => state.cycle_environment(),
            KeyCode::Char('n') => {
                execute_action(
                    PaletteAction::NewRequest,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Char('s') => {
                execute_action(
                    PaletteAction::SaveRequest,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Char('R') => {
                execute_action(
                    PaletteAction::RenameRequest,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                execute_action(
                    PaletteAction::DeleteRequest,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Char('e') => {
                execute_action(
                    PaletteAction::OpenExternalEditor,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Char('c') => {
                execute_action(
                    PaletteAction::ShowCurl,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            }
            KeyCode::Char('i') => {
                state.focus = FocusPane::Request;
                state.mode = InputMode::Insert;
            }
            KeyCode::Char('u') => {
                state.focus = FocusPane::Request;
                state.active_field = RequestField::Url;
                state.mode = InputMode::Insert;
            }
            KeyCode::Char('b') => {
                state.focus = FocusPane::Request;
                state.active_field = RequestField::BodyOrTabText;
                state.mode = InputMode::Insert;
            }
            KeyCode::Char('[') => state.response_tab = state.response_tab.prev(),
            KeyCode::Char(']') => state.response_tab = state.response_tab.next(),
            KeyCode::Char('j') | KeyCode::Down => match state.focus {
                FocusPane::Collections => {
                    let len = state.flattened_entries().len();
                    if state.selected_entry_idx + 1 < len {
                        state.selected_entry_idx += 1;
                    }
                }
                FocusPane::Response => {
                    state.response_scroll = state.response_scroll.saturating_add(1);
                }
                FocusPane::Request => {
                    state.active_field = RequestField::BodyOrTabText;
                }
            },
            KeyCode::Char('k') | KeyCode::Up => match state.focus {
                FocusPane::Collections => {
                    state.selected_entry_idx = state.selected_entry_idx.saturating_sub(1);
                }
                FocusPane::Response => {
                    state.response_scroll = state.response_scroll.saturating_sub(1);
                }
                FocusPane::Request => {
                    state.active_field = RequestField::Url;
                }
            },
            KeyCode::Enter if state.focus == FocusPane::Collections => {
                state.load_selected_entry();
            }
            _ => {}
        },
    }

    Ok(())
}

fn handle_modal_key(key: KeyEvent, state: &mut AppState, runtime: &mut RuntimeCtx) -> Result<()> {
    match &mut state.modal {
        ModalState::None => {}
        ModalState::Help => {
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter) {
                state.modal = ModalState::None;
            }
        }
        ModalState::ConfirmDelete {
            collection_idx,
            request_idx,
            ..
        } => {
            let (c_idx, r_idx) = (*collection_idx, *request_idx);
            match key.code {
                KeyCode::Char('y') | KeyCode::Enter => {
                    if let Some(col) = state.collections.get_mut(c_idx)
                        && r_idx < col.requests.len()
                    {
                        let removed = col.requests.remove(r_idx);
                        runtime.store.save_collection(col)?;
                        state.selected_entry_idx = state.selected_entry_idx.saturating_sub(1);
                        state.status_message = format!("Deleted `{}`", removed.name);
                    }
                    state.modal = ModalState::None;
                }
                KeyCode::Char('n') | KeyCode::Esc => {
                    state.modal = ModalState::None;
                }
                _ => {}
            }
        }
        ModalState::RenameRequest {
            collection_idx,
            request_idx,
            name,
        } => {
            let (c_idx, r_idx) = (*collection_idx, *request_idx);
            match key.code {
                KeyCode::Esc => state.modal = ModalState::None,
                KeyCode::Enter => {
                    let new_name = name.as_str().trim().to_string();
                    if !new_name.is_empty()
                        && let Some(col) = state.collections.get_mut(c_idx)
                        && let Some(req) = col.requests.get_mut(r_idx)
                    {
                        req.name = new_name.clone();
                        if state.current_request.id == req.id {
                            state.current_request.name = new_name.clone();
                        }
                        runtime.store.save_collection(col)?;
                        state.status_message = format!("Renamed to `{new_name}`");
                    }
                    state.modal = ModalState::None;
                }
                KeyCode::Left => name.move_left(),
                KeyCode::Right => name.move_right(),
                KeyCode::Home => name.move_home(),
                KeyCode::End => name.move_end(),
                KeyCode::Backspace => name.backspace(),
                KeyCode::Delete => name.delete(),
                KeyCode::Char(c) => name.insert_char(c),
                _ => {}
            }
        }
        ModalState::NewRequest {
            name,
            collection,
            active_field,
        } => match key.code {
            KeyCode::Esc => state.modal = ModalState::None,
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                *active_field = usize::from(*active_field == 0);
            }
            KeyCode::Enter => {
                let req_name = name.as_str().trim().to_string();
                let col_id = collection.as_str().trim().to_string();
                if !req_name.is_empty() {
                    let col_id = if col_id.is_empty() {
                        "default".to_string()
                    } else {
                        col_id
                    };
                    let slug = req_name
                        .to_ascii_lowercase()
                        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
                    let req = RequestSpec {
                        id: slug,
                        name: req_name,
                        url: "{{base_url}}/".to_string(),
                        ..Default::default()
                    };
                    let c_idx =
                        if let Some(idx) = state.collections.iter().position(|c| c.id == col_id) {
                            state.collections[idx].requests.push(req.clone());
                            idx
                        } else {
                            state.collections.push(Collection {
                                id: col_id.clone(),
                                name: col_id,
                                description: None,
                                requests: vec![req.clone()],
                            });
                            state.collections.len() - 1
                        };
                    runtime.store.save_collection(&state.collections[c_idx])?;
                    state.current_collection_idx = Some(c_idx);
                    state.current_request = req;
                    state.url_buf.set_text(&state.current_request.url);
                    state.sync_tab_buffer_from_request();
                    state.status_message = format!("Created `{}`", state.current_request.name);
                }
                state.modal = ModalState::None;
            }
            _ => {
                let target = if *active_field == 0 { name } else { collection };
                match key.code {
                    KeyCode::Left => target.move_left(),
                    KeyCode::Right => target.move_right(),
                    KeyCode::Home => target.move_home(),
                    KeyCode::End => target.move_end(),
                    KeyCode::Backspace => target.backspace(),
                    KeyCode::Delete => target.delete(),
                    KeyCode::Char(c) => target.insert_char(c),
                    _ => {}
                }
            }
        },
        ModalState::ProjectPicker {
            cwd,
            path_input,
            recent,
            selected,
            focus_input,
            error,
            allow_dismiss,
        } => {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('n') {
                let target = cwd.clone();
                let proj_name = target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("xmres-project");
                let store = ProjectStore::new(&target);
                store.init_project(proj_name)?;
                let (new_rt, loaded) = RuntimeCtx::open_dir(&target)?;
                *runtime = new_rt;
                if let Some((proj, envs, cols)) = loaded {
                    state.reload_project(proj, envs, cols);
                }
                state.modal = ModalState::None;
                return Ok(());
            }

            match key.code {
                KeyCode::Esc if *allow_dismiss => {
                    state.modal = ModalState::None;
                }
                KeyCode::Char('q') if !*focus_input => {
                    state.should_quit = true;
                }
                KeyCode::Tab | KeyCode::BackTab => {
                    *focus_input = !*focus_input;
                }
                KeyCode::Up if !*focus_input => {
                    *selected = selected.saturating_sub(1);
                }
                KeyCode::Down if !*focus_input => {
                    if *selected + 1 < recent.len() {
                        *selected += 1;
                    }
                }
                KeyCode::Enter => {
                    let chosen_path = if *focus_input || recent.is_empty() {
                        PathBuf::from(path_input.as_str().trim())
                    } else {
                        recent[*selected].path.clone()
                    };

                    match RuntimeCtx::open_dir(&chosen_path) {
                        Ok((new_rt, Some((proj, envs, cols)))) => {
                            *runtime = new_rt;
                            state.reload_project(proj, envs, cols);
                            state.modal = ModalState::None;
                        }
                        Ok((_, None)) => {
                            *error = Some(format!(
                                "No .xmres/project.yaml at `{}` (press Ctrl+N to init in current dir)",
                                chosen_path.display()
                            ));
                        }
                        Err(e) => {
                            *error = Some(e.to_string());
                        }
                    }
                }
                _ if *focus_input => match key.code {
                    KeyCode::Left => path_input.move_left(),
                    KeyCode::Right => path_input.move_right(),
                    KeyCode::Home => path_input.move_home(),
                    KeyCode::End => path_input.move_end(),
                    KeyCode::Backspace => path_input.backspace(),
                    KeyCode::Delete => path_input.delete(),
                    KeyCode::Char(c) => path_input.insert_char(c),
                    _ => {}
                },
                _ => {}
            }
        }
    }
    Ok(())
}

fn switch_request_tab(state: &mut AppState, tab: RequestTab) {
    state.apply_tab_buffer_to_request();
    state.request_tab = tab;
    state.sync_tab_buffer_from_request();
}

fn execute_action(
    action: PaletteAction,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
    active_cancel: &mut Option<CancellationToken>,
) -> Result<()> {
    match action {
        PaletteAction::Quit => state.should_quit = true,
        PaletteAction::ShowHelp => state.modal = ModalState::Help,
        PaletteAction::OpenProject => {
            let cwd = runtime.store.root().to_path_buf();
            state.modal = ModalState::ProjectPicker {
                cwd: cwd.clone(),
                path_input: TextBuffer::from_text(cwd.display().to_string()),
                recent: runtime.recent_store.list(),
                selected: 0,
                focus_input: false,
                error: None,
                allow_dismiss: state.project_loaded,
            };
        }
        PaletteAction::CycleEnvironment => state.cycle_environment(),
        PaletteAction::ShowCurl => {
            state.response_tab = crate::state::ResponseTab::Curl;
            state.focus = FocusPane::Response;
        }
        PaletteAction::NewRequest => {
            let default_col = state
                .collections
                .first()
                .map(|c| c.id.clone())
                .unwrap_or_else(|| "default".to_string());
            let count = state.flattened_entries().len() + 1;
            state.modal = ModalState::NewRequest {
                name: TextBuffer::from_text(format!("Request {count}")),
                collection: TextBuffer::from_text(default_col),
                active_field: 0,
            };
        }
        PaletteAction::RenameRequest => {
            let entries = state.flattened_entries();
            if let Some(entry) = entries.get(state.selected_entry_idx) {
                state.modal = ModalState::RenameRequest {
                    collection_idx: entry.collection_idx,
                    request_idx: entry.request_idx,
                    name: TextBuffer::from_text(&entry.request.name),
                };
            }
        }
        PaletteAction::DeleteRequest => {
            let entries = state.flattened_entries();
            if let Some(entry) = entries.get(state.selected_entry_idx) {
                state.modal = ModalState::ConfirmDelete {
                    collection_idx: entry.collection_idx,
                    request_idx: entry.request_idx,
                    label: entry.request.name.clone(),
                };
            }
        }
        PaletteAction::SaveRequest => {
            if !state.project_loaded {
                state.status_message = "Open or initialize a project first ('o')".to_string();
                return Ok(());
            }
            state.apply_tab_buffer_to_request();
            if state.collections.is_empty() {
                state.collections.push(Collection {
                    id: "default".to_string(),
                    name: "Default".to_string(),
                    description: None,
                    requests: Vec::new(),
                });
            }
            let c_idx = state
                .current_collection_idx
                .filter(|&i| i < state.collections.len())
                .unwrap_or(0);
            let col = &mut state.collections[c_idx];
            if let Some(existing) = col
                .requests
                .iter_mut()
                .find(|r| r.id == state.current_request.id)
            {
                *existing = state.current_request.clone();
            } else {
                col.requests.push(state.current_request.clone());
            }
            runtime.store.save_collection(col)?;
            state.status_message =
                format!("Saved `{}` to `{}`", state.current_request.name, col.name);
        }
        PaletteAction::OpenExternalEditor => {
            disable_raw_mode()?;
            execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
            let edited = edit_in_external_editor(state.tab_editor_buf.as_str(), "json");
            enable_raw_mode()?;
            execute!(terminal.backend_mut(), EnterAlternateScreen)?;
            terminal.clear()?;

            match edited {
                Ok(content) => {
                    state.tab_editor_buf.set_text(content);
                    state.apply_tab_buffer_to_request();
                    state.status_message = "Updated from external editor".to_string();
                }
                Err(e) => {
                    state.status_message = format!("Editor error: {e}");
                }
            }
        }
        PaletteAction::CancelRequest => {
            if let Some(cancel) = active_cancel.take() {
                cancel.cancel();
                state.is_loading = false;
                state.status_message = "Request cancelled".to_string();
            }
        }
        PaletteAction::SendRequest => {
            state.apply_tab_buffer_to_request();
            let mut ctx = VariableContext::new();
            let mut resolved_secrets = Vec::new();
            if let Some(env) = state.active_environment() {
                ctx.extend(env.variables.clone());
                for (name, sref) in &env.secrets {
                    if let Ok(Some(val)) = runtime.secret_store.resolve(&env.name, name, sref) {
                        resolved_secrets.push(val.clone());
                        ctx.insert(name.clone(), val);
                    }
                }
            }

            let resolved = match ctx.resolve_request(&state.current_request) {
                Ok(r) => r,
                Err(e) => {
                    state.status_message = format!("Variable error: {e}");
                    return Ok(());
                }
            };

            if let Some(prev) = active_cancel.take() {
                prev.cancel();
            }

            let cancel = CancellationToken::new();
            *active_cancel = Some(cancel.clone());
            state.is_loading = true;
            state.status_message = format!("Sending {} {}...", resolved.method, resolved.url);

            let client = client.clone();
            let timeout_ms = state.project.timeout_ms;
            let tests = state.current_request.tests.clone();
            let tx = tx.clone();

            tokio::spawn(async move {
                let mut result = client.execute(&resolved, timeout_ms, cancel).await;
                result.assertions = evaluate_assertions(&tests, result.response.as_ref());
                let _ = tx.send(AsyncEvent::RequestFinished {
                    result,
                    secrets: resolved_secrets,
                });
            });
        }
    }

    Ok(())
}
