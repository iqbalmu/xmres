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
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyModifiers,
    MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xmres_core::{
    ApiKeyLocation, Collection, ExecutionResult, KeyValue, ProjectConfig, RequestSpec, SecretRef,
    SecretSource, VariableContext, testing::evaluate_assertions,
};
use xmres_http_client::HttpClient;
use xmres_secrets::{CompositeSecretStore, SecretStore};
use xmres_storage::recent::RecentProjectsStore;
use xmres_storage::session::{SavedSession, SavedTabState, SessionStore};
use xmres_storage::{ProjectStore, history::HistoryStore};

use crate::editor::edit_in_external_editor;
use crate::state::{
    AppState, AuthKind, EnvManagerFocus, EnvManagerSubModal, FocusPane, InputMode, ModalState,
    PaletteAction, PickerView, RequestField, RequestTab, ResizeDrag, autocomplete_path,
    load_dir_entries,
};
use crate::text_edit::TextBuffer;

enum AsyncEvent {
    RequestFinished {
        project_root: PathBuf,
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

    fn sync_to_root(&mut self, root: &Path) {
        let store = ProjectStore::new(root);
        self.secret_store = CompositeSecretStore::new(store.xmres_dir());
        self.history_store = HistoryStore::open(&store.history_db_path()).ok();
        self.store = store;
    }
}

pub async fn run(initial_path: Option<PathBuf>) -> Result<()> {
    let explicit_arg = initial_path.is_some();
    let target_dir = match initial_path {
        Some(p) => p,
        None => std::env::current_dir()?,
    };

    let session_store = SessionStore::default_location();
    let saved_session = session_store.load();

    let (mut runtime, loaded) = RuntimeCtx::open_dir(&target_dir)?;
    let mut state = AppState::new(ProjectConfig::default(), vec![], vec![], false);

    if let Some(ref sess) = saved_session {
        for saved_tab in &sess.tabs {
            if let Ok((_, Some((proj, envs, cols)))) = RuntimeCtx::open_dir(&saved_tab.root) {
                state.open_or_switch_project(saved_tab.root.clone(), proj, envs, cols);
                if let Some(env_name) = &saved_tab.active_env
                    && let Some(idx) = state.environments.iter().position(|e| &e.name == env_name)
                {
                    state.active_env_idx = idx;
                }
                if let Some(req_id) = &saved_tab.selected_request_id {
                    let entries = state.flattened_entries();
                    if let Some(pos) = entries.iter().position(|e| &e.request.id == req_id) {
                        state.selected_entry_idx = pos;
                        state.load_selected_entry();
                    }
                }
                if let Some(draft) = &saved_tab.draft_request {
                    state.current_request = draft.clone();
                    state.sync_forms_from_request();
                }
                state.save_active_tab_snapshot();
            }
        }
        state.show_sidebar = sess.show_sidebar;
        if let Some(p) = sess.sidebar_pct {
            state.sidebar_pct = p.clamp(12, 60);
        }
        if let Some(p) = sess.request_pct {
            state.request_pct = p.clamp(20, 80);
        }
    }

    if let Some((proj, envs, cols)) = loaded {
        state.open_or_switch_project(target_dir.clone(), proj, envs, cols);
        runtime.sync_to_root(&state.project_root);
    } else if !explicit_arg && !state.tabs.is_empty() {
        let idx = saved_session
            .as_ref()
            .map(|s| s.active_tab_idx.min(state.tabs.len() - 1))
            .unwrap_or(0);
        state.restore_tab(idx);
        runtime.sync_to_root(&state.project_root);
    } else if !explicit_arg && let Some(scratch) = saved_session.and_then(|s| s.scratchpad_request)
    {
        state.current_request = scratch;
        state.sync_forms_from_request();
        state.enter_scratchpad();
    } else {
        let recent = runtime.recent_store.list();
        let view = if recent.is_empty() {
            PickerView::Browse
        } else {
            PickerView::Recent
        };
        state.modal = ModalState::ProjectPicker {
            cwd: target_dir.clone(),
            browse_dir: target_dir.clone(),
            dir_entries: load_dir_entries(&target_dir),
            dir_selected: 0,
            path_input: TextBuffer::from_text(target_dir.display().to_string()),
            recent,
            recent_selected: 0,
            view,
            editing: false,
            error: None,
            allow_dismiss: false,
        };
    }

    let client = HttpClient::new();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = run_event_loop(&mut terminal, &mut state, &client, &mut runtime).await;

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    save_session_state(&mut state, &session_store);

    res
}

fn save_session_state(state: &mut AppState, session_store: &SessionStore) {
    state.apply_forms_to_request();
    if state.project_loaded {
        state.save_active_tab_snapshot();
    }
    let tabs: Vec<SavedTabState> = state
        .tabs
        .iter()
        .map(|t| SavedTabState {
            root: t.root.clone(),
            active_env: t.environments.get(t.active_env_idx).map(|e| e.name.clone()),
            selected_request_id: Some(t.current_request.id.clone()),
            draft_request: Some(t.current_request.clone()),
        })
        .collect();
    let scratchpad_request = if !state.project_loaded && state.tabs.is_empty() {
        Some(state.current_request.clone())
    } else {
        None
    };
    let sess = SavedSession {
        tabs,
        active_tab_idx: state.active_tab_idx,
        show_sidebar: state.show_sidebar,
        scratchpad_request,
        sidebar_pct: Some(state.sidebar_pct),
        request_pct: Some(state.request_pct),
    };
    let _ = session_store.save(&sess);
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
                AsyncEvent::RequestFinished {
                    project_root,
                    result,
                    secrets,
                } => {
                    if !project_root.as_os_str().is_empty() {
                        let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
                        let hstore =
                            HistoryStore::open(&ProjectStore::new(&project_root).history_db_path());
                        if let Ok(h) = hstore {
                            let _ = h.record(&result, &secret_refs);
                        }
                    }
                    active_cancel = None;
                    if project_root == state.project_root {
                        state.is_loading = false;
                        state.response_scroll = 0;
                        state.status_message = if let Some(err) = &result.error {
                            format!("Error: {err}")
                        } else if let Some(resp) = &result.response {
                            format!(
                                "{} {} in {}ms",
                                resp.status, resp.status_text, resp.duration_ms
                            )
                        } else {
                            "Done".to_string()
                        };
                        state.last_result = Some(result);
                    } else if let Some(tab) = state.tabs.iter_mut().find(|t| t.root == project_root)
                    {
                        tab.is_loading = false;
                        tab.response_scroll = 0;
                        tab.last_result = Some(result);
                    }
                }
            }
        }

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) => {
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
                Event::Mouse(mouse) => {
                    handle_mouse(
                        mouse,
                        terminal,
                        state,
                        client,
                        runtime,
                        &tx,
                        &mut active_cancel,
                    )?;
                }
                _ => {}
            }
        }
    }

    Ok(())
}

fn rect_contains(r: Rect, col: u16, row: u16) -> bool {
    r.width > 0
        && r.height > 0
        && col >= r.x
        && col < r.x.saturating_add(r.width)
        && row >= r.y
        && row < r.y.saturating_add(r.height)
}

fn handle_mouse(
    mouse: MouseEvent,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
    active_cancel: &mut Option<CancellationToken>,
) -> Result<()> {
    if !matches!(state.modal, ModalState::None) || state.mode == InputMode::CommandPalette {
        return Ok(());
    }

    let col = mouse.column;
    let row = mouse.row;

    match mouse.kind {
        MouseEventKind::Up(MouseButton::Left) => {
            state.resize_drag = None;
        }
        MouseEventKind::Drag(MouseButton::Left) => match state.resize_drag {
            Some(ResizeDrag::Sidebar) if state.layout.main_area.width > 0 => {
                let rel = col.saturating_sub(state.layout.main_area.x) as u32;
                let pct = (rel * 100 / state.layout.main_area.width as u32) as u16;
                state.sidebar_pct = pct.clamp(12, 60);
            }
            Some(ResizeDrag::Vertical) if state.layout.right_area.height > 0 => {
                let rel = row.saturating_sub(state.layout.right_area.y) as u32;
                let pct = (rel * 100 / state.layout.right_area.height as u32) as u16;
                state.request_pct = pct.clamp(20, 80);
            }
            _ => {}
        },
        MouseEventKind::ScrollUp => {
            if rect_contains(state.layout.response_pane, col, row) {
                state.response_scroll = state.response_scroll.saturating_sub(3);
            } else if rect_contains(state.layout.collections_pane, col, row) {
                state.selected_entry_idx = state.selected_entry_idx.saturating_sub(1);
            }
        }
        MouseEventKind::ScrollDown => {
            if rect_contains(state.layout.response_pane, col, row) {
                state.response_scroll = state.response_scroll.saturating_add(3);
            } else if rect_contains(state.layout.collections_pane, col, row) {
                let len = state.flattened_entries().len();
                if state.selected_entry_idx + 1 < len {
                    state.selected_entry_idx += 1;
                }
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if state.show_sidebar
                && state.layout.collections_pane.width > 0
                && row >= state.layout.main_area.y
                && row < state.layout.main_area.bottom()
                && col >= state.layout.collections_pane.right().saturating_sub(1)
                && col <= state.layout.collections_pane.right()
            {
                state.resize_drag = Some(ResizeDrag::Sidebar);
                return Ok(());
            }
            if state.layout.request_pane.height > 0
                && col >= state.layout.right_area.x
                && col < state.layout.right_area.right()
                && row >= state.layout.request_pane.bottom().saturating_sub(1)
                && row <= state.layout.request_pane.bottom()
            {
                state.resize_drag = Some(ResizeDrag::Vertical);
                return Ok(());
            }

            if state.mode == InputMode::Insert {
                commit_insert_cell(state);
                state.mode = InputMode::Normal;
            }

            if let Some((tab_idx, _)) = state
                .layout
                .project_tab_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                state.switch_project_tab(tab_idx);
                runtime.sync_to_root(&state.project_root);
            } else if rect_contains(state.layout.new_tab_btn, col, row) {
                execute_action(
                    PaletteAction::OpenProject,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            } else if rect_contains(state.layout.env_btn, col, row) {
                state.open_env_manager();
            } else if rect_contains(state.layout.open_btn, col, row) {
                execute_action(
                    PaletteAction::OpenProject,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                    active_cancel,
                )?;
            } else if rect_contains(state.layout.help_btn, col, row) {
                state.modal = ModalState::Help;
            } else if rect_contains(state.layout.method_btn, col, row) {
                state.focus = FocusPane::Request;
                state.current_request.method = state.current_request.method.next();
            } else if rect_contains(state.layout.send_btn, col, row) {
                if state.is_loading {
                    execute_action(
                        PaletteAction::CancelRequest,
                        terminal,
                        state,
                        client,
                        runtime,
                        tx,
                        active_cancel,
                    )?;
                } else {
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
            } else if rect_contains(state.layout.url_box, col, row) {
                state.focus = FocusPane::Request;
                state.active_field = RequestField::Url;
                state.mode = InputMode::Insert;
            } else if let Some((tab, _)) = state
                .layout
                .req_tab_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                state.focus = FocusPane::Request;
                state.request_tab = tab;
                state.active_field = RequestField::TabContent;
            } else if let Some((tab, _)) = state
                .layout
                .resp_tab_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                state.focus = FocusPane::Response;
                state.response_tab = tab;
            } else if rect_contains(state.layout.collections_pane, col, row) {
                state.focus = FocusPane::Collections;
                let top = state.layout.collection_items_top_y;
                if row >= top {
                    let idx = (row - top) as usize;
                    if idx < state.flattened_entries().len() {
                        state.selected_entry_idx = idx;
                        state.load_selected_entry();
                    }
                }
            } else if rect_contains(state.layout.req_content, col, row) {
                state.focus = FocusPane::Request;
                state.active_field = RequestField::TabContent;
                if state.request_tab == RequestTab::Body {
                    state.mode = InputMode::Insert;
                }
            } else if rect_contains(state.layout.request_pane, col, row) {
                state.focus = FocusPane::Request;
            } else if rect_contains(state.layout.response_pane, col, row) {
                state.focus = FocusPane::Response;
            }
        }
        _ => {}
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

    if key.modifiers.contains(KeyModifiers::ALT)
        && let KeyCode::Char(c) = key.code
        && let Some(digit) = c.to_digit(10)
        && (1..=9).contains(&digit)
    {
        let idx = (digit - 1) as usize;
        if idx < state.tabs.len() {
            state.switch_project_tab(idx);
            runtime.sync_to_root(&state.project_root);
        }
        return Ok(());
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('w') {
        if state.close_active_project_tab() {
            runtime.sync_to_root(&state.project_root);
        } else {
            let cwd = std::env::current_dir().unwrap_or_else(|_| state.project_root.clone());
            let recent = runtime.recent_store.list();
            let view = if recent.is_empty() {
                PickerView::Browse
            } else {
                PickerView::Recent
            };
            state.modal = ModalState::ProjectPicker {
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
                allow_dismiss: false,
            };
        }
        return Ok(());
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
        state.mode = InputMode::CommandPalette;
        state.palette_query.clear();
        state.palette_selected = 0;
        return Ok(());
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
        commit_insert_cell(state);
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

    if key.code == KeyCode::F(5) {
        commit_insert_cell(state);
        state.mode = InputMode::Normal;
        return execute_action(
            PaletteAction::SendRequest,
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
        InputMode::Insert => handle_insert_key(key, state),
        InputMode::Normal => {
            handle_normal_key(key, terminal, state, client, runtime, tx, active_cancel)?;
        }
    }

    Ok(())
}

fn handle_insert_key(key: KeyEvent, state: &mut AppState) {
    if let Some((_, items)) = state.var_autocomplete_candidates() {
        match key.code {
            KeyCode::Esc => {
                state.var_ac_dismissed = true;
                return;
            }
            KeyCode::Down => {
                state.var_ac_selected = (state.var_ac_selected + 1) % items.len();
                return;
            }
            KeyCode::Up => {
                state.var_ac_selected = (state.var_ac_selected + items.len() - 1) % items.len();
                return;
            }
            KeyCode::Tab | KeyCode::Enter => {
                if state.accept_var_autocomplete() {
                    if state.active_field == RequestField::TabContent
                        && matches!(
                            state.request_tab,
                            RequestTab::Headers | RequestTab::Query | RequestTab::Tests
                        )
                    {
                        commit_insert_cell(state);
                    } else {
                        state.apply_forms_to_request();
                    }
                    return;
                }
            }
            _ => {}
        }
    }

    if matches!(key.code, KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete) {
        state.var_ac_dismissed = false;
        state.var_ac_selected = 0;
    }

    if key.code == KeyCode::Esc {
        state.var_ac_dismissed = false;
        state.var_ac_selected = 0;
        commit_insert_cell(state);
        state.mode = InputMode::Normal;
        return;
    }

    if state.active_field == RequestField::Url {
        if key.code == KeyCode::Enter {
            state.apply_forms_to_request();
            state.mode = InputMode::Normal;
            return;
        }
        apply_text_key(key, &mut state.url_buf, false);
        state.apply_forms_to_request();
        return;
    }

    match state.request_tab {
        RequestTab::Body => {
            apply_text_key(key, &mut state.body_buf, true);
            state.apply_forms_to_request();
        }
        RequestTab::Headers | RequestTab::Query => {
            if key.code == KeyCode::Enter {
                commit_insert_cell(state);
                state.mode = InputMode::Normal;
            } else if key.code == KeyCode::Tab {
                commit_insert_cell(state);
                state.kv_state.selected_col = usize::from(state.kv_state.selected_col == 0);
                load_kv_cell_into_buf(state);
            } else {
                apply_text_key(key, &mut state.kv_state.edit_buf, false);
            }
        }
        RequestTab::Auth => {
            if key.code == KeyCode::Enter {
                state.apply_forms_to_request();
                state.mode = InputMode::Normal;
            } else if let Some(buf) = state.auth_form.active_buffer_mut() {
                apply_text_key(key, buf, false);
                state.apply_forms_to_request();
            }
        }
        RequestTab::Tests => {
            if key.code == KeyCode::Enter {
                commit_insert_cell(state);
                state.mode = InputMode::Normal;
            } else {
                apply_text_key(key, &mut state.tests_edit_buf, false);
            }
        }
    }
}

fn apply_text_key(key: KeyEvent, buf: &mut TextBuffer, multiline: bool) {
    match key.code {
        KeyCode::Enter if multiline => buf.insert_char('\n'),
        KeyCode::Left => buf.move_left(),
        KeyCode::Right => buf.move_right(),
        KeyCode::Up if multiline => buf.move_up(),
        KeyCode::Down if multiline => buf.move_down(),
        KeyCode::Home => buf.move_home(),
        KeyCode::End => buf.move_end(),
        KeyCode::Backspace => buf.backspace(),
        KeyCode::Delete => buf.delete(),
        KeyCode::Char(c) => buf.insert_char(c),
        _ => {}
    }
}

fn response_plain_text(state: &AppState) -> (String, &'static str) {
    match state.response_tab {
        crate::state::ResponseTab::Curl => (xmres_core::curl::to_curl(&state.current_request), "sh"),
        crate::state::ResponseTab::Body => match &state.last_result {
            Some(res) => {
                if let Some(err) = &res.error {
                    (err.clone(), "txt")
                } else if let Some(resp) = &res.response {
                    if let Some(pretty) = resp.pretty_json() {
                        (pretty, "json")
                    } else {
                        (resp.body_text().into_owned(), "txt")
                    }
                } else {
                    (String::new(), "txt")
                }
            }
            None => (String::new(), "txt"),
        },
        crate::state::ResponseTab::Headers => match &state.last_result {
            Some(res) if res.response.is_some() => {
                let s = res
                    .response
                    .as_ref()
                    .unwrap()
                    .headers
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                (s, "txt")
            }
            _ => (String::new(), "txt"),
        },
        crate::state::ResponseTab::Tests => match &state.last_result {
            Some(res) => {
                let s = res
                    .assertions
                    .iter()
                    .map(|a| {
                        let tag = if a.passed { "PASS" } else { "FAIL" };
                        format!("[{tag}] {} -- {}", a.expression, a.message)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                (s, "txt")
            }
            None => (String::new(), "txt"),
        },
    }
}

fn jump_to_response_match(state: &mut AppState) {
    let q = state.response_search_query.to_lowercase();
    if q.is_empty() {
        return;
    }
    let (txt, _) = response_plain_text(state);
    let mut match_lines = Vec::new();
    for (line_idx, line) in txt.lines().enumerate() {
        let lower = line.to_lowercase();
        let mut pos = 0;
        while let Some(rel) = lower[pos..].find(&q) {
            match_lines.push(line_idx);
            pos += rel + q.len();
        }
    }
    if !match_lines.is_empty() {
        let idx = state.response_search_match_idx % match_lines.len();
        state.response_search_match_idx = idx;
        state.response_scroll = match_lines[idx].saturating_sub(2) as u16;
    }
}

fn load_kv_cell_into_buf(state: &mut AppState) {
    let row = state.kv_state.selected_row;
    let col = state.kv_state.selected_col;
    let text = state
        .active_kv_list()
        .get(row)
        .map(|kv| {
            if col == 0 {
                kv.key.clone()
            } else {
                kv.value.clone()
            }
        })
        .unwrap_or_default();
    state.kv_state.edit_buf.set_text(text);
}

fn commit_insert_cell(state: &mut AppState) {
    if state.mode != InputMode::Insert || state.active_field != RequestField::TabContent {
        state.apply_forms_to_request();
        return;
    }
    match state.request_tab {
        RequestTab::Headers | RequestTab::Query => {
            let row = state.kv_state.selected_row;
            let col = state.kv_state.selected_col;
            let val = state.kv_state.edit_buf.as_str().to_string();
            if let Some(list) = state.active_kv_list_mut()
                && let Some(item) = list.get_mut(row)
            {
                if col == 0 {
                    item.key = val;
                } else {
                    item.value = val;
                }
            }
        }
        RequestTab::Tests => {
            let idx = state.tests_selected;
            let val = state.tests_edit_buf.as_str().trim().to_string();
            if idx < state.current_request.tests.len() {
                if val.is_empty() {
                    state.current_request.tests.remove(idx);
                    state.tests_selected = state.tests_selected.saturating_sub(1);
                } else {
                    state.current_request.tests[idx] = val;
                }
            }
        }
        _ => {}
    }
    state.apply_forms_to_request();
}

fn handle_normal_key(
    key: KeyEvent,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
    active_cancel: &mut Option<CancellationToken>,
) -> Result<()> {
    if state.response_search_active {
        match key.code {
            KeyCode::Esc => {
                state.response_search_active = false;
                state.response_search_query.clear();
                state.response_search_buf.clear();
                state.response_search_match_idx = 0;
            }
            KeyCode::Enter => {
                state.response_search_active = false;
                state.response_search_query = state.response_search_buf.as_str().to_string();
                jump_to_response_match(state);
            }
            _ => {
                apply_text_key(key, &mut state.response_search_buf, false);
                state.response_search_query = state.response_search_buf.as_str().to_string();
                state.response_search_match_idx = 0;
                jump_to_response_match(state);
            }
        }
        return Ok(());
    }

    match key.code {
        KeyCode::Char('q') => state.should_quit = true,
        KeyCode::Char('1') => {
            state.show_sidebar = true;
            state.focus = FocusPane::Collections;
            if state.zoomed_pane.is_some() {
                state.zoomed_pane = Some(FocusPane::Collections);
            }
        }
        KeyCode::Char('2') => {
            state.focus = FocusPane::Request;
            if state.zoomed_pane.is_some() {
                state.zoomed_pane = Some(FocusPane::Request);
            }
        }
        KeyCode::Char('3') => {
            state.focus = FocusPane::Response;
            if state.zoomed_pane.is_some() {
                state.zoomed_pane = Some(FocusPane::Response);
            }
        }
        KeyCode::Char('z') | KeyCode::Char('f') => {
            if state.zoomed_pane == Some(state.focus) {
                state.zoomed_pane = None;
            } else {
                state.zoomed_pane = Some(state.focus);
            }
        }
        KeyCode::Char('\\') => {
            state.show_sidebar = !state.show_sidebar;
            if !state.show_sidebar && state.focus == FocusPane::Collections {
                state.focus = FocusPane::Request;
            }
        }
        KeyCode::Tab => match state.focus {
            FocusPane::Request => state.request_tab = state.request_tab.next(),
            FocusPane::Response => state.response_tab = state.response_tab.next(),
            FocusPane::Collections => {}
        },
        KeyCode::BackTab => match state.focus {
            FocusPane::Request => state.request_tab = state.request_tab.prev(),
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
        KeyCode::Char('?') => state.modal = ModalState::Help,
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
                state.status_message = "Cancelled request".to_string();
            } else if !state.response_search_query.is_empty() {
                state.response_search_query.clear();
                state.response_search_buf.clear();
                state.response_search_match_idx = 0;
            } else if state.zoomed_pane.is_some() {
                state.zoomed_pane = None;
            }
        }
        KeyCode::Char('m') => {
            state.current_request.method = state.current_request.method.next();
        }
        KeyCode::Char('E') => state.open_env_manager(),
        KeyCode::Char('w') if state.focus == FocusPane::Response => {
            state.response_wrap = !state.response_wrap;
            state.response_hscroll = 0;
            state.status_message = if state.response_wrap {
                "Response wrap: ON".to_string()
            } else {
                "Response wrap: OFF (use Left/Right to scroll)".to_string()
            };
        }
        KeyCode::Char('/') if state.focus == FocusPane::Response => {
            state.response_search_active = true;
            state.response_search_buf.set_text(&state.response_search_query);
        }
        KeyCode::Char('n') if state.focus == FocusPane::Response && !state.response_search_query.is_empty() => {
            state.response_search_match_idx = state.response_search_match_idx.saturating_add(1);
            jump_to_response_match(state);
        }
        KeyCode::Char('N') if state.focus == FocusPane::Response && !state.response_search_query.is_empty() => {
            state.response_search_match_idx = state.response_search_match_idx.saturating_sub(1);
            jump_to_response_match(state);
        }
        KeyCode::PageDown if state.focus == FocusPane::Response => {
            state.response_scroll = state.response_scroll.saturating_add(15);
        }
        KeyCode::PageUp if state.focus == FocusPane::Response => {
            state.response_scroll = state.response_scroll.saturating_sub(15);
        }
        KeyCode::Char('d')
            if state.focus == FocusPane::Response && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            state.response_scroll = state.response_scroll.saturating_add(15);
        }
        KeyCode::Char('u')
            if state.focus == FocusPane::Response && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            state.response_scroll = state.response_scroll.saturating_sub(15);
        }
        KeyCode::Char('g') | KeyCode::Home if state.focus == FocusPane::Response => {
            state.response_scroll = 0;
            state.response_hscroll = 0;
        }
        KeyCode::Char('G') | KeyCode::End if state.focus == FocusPane::Response => {
            let (txt, _) = response_plain_text(state);
            let lines = txt.lines().count();
            state.response_scroll = lines.saturating_sub(5) as u16;
        }
        KeyCode::Left | KeyCode::Char('h') if state.focus == FocusPane::Response && !state.response_wrap => {
            state.response_hscroll = state.response_hscroll.saturating_sub(4);
        }
        KeyCode::Right | KeyCode::Char('l') if state.focus == FocusPane::Response && !state.response_wrap => {
            state.response_hscroll = state.response_hscroll.saturating_add(4);
        }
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
        KeyCode::Char('u') => {
            state.focus = FocusPane::Request;
            state.active_field = RequestField::Url;
            state.mode = InputMode::Insert;
        }
        KeyCode::Char('b') => {
            state.focus = FocusPane::Request;
            state.request_tab = RequestTab::Body;
            state.active_field = RequestField::TabContent;
            state.mode = InputMode::Insert;
        }
        KeyCode::Char('i') => {
            state.focus = FocusPane::Request;
            enter_edit_on_active_field(state);
        }
        KeyCode::Char('[') => {
            state.prev_project_tab();
            runtime.sync_to_root(&state.project_root);
        }
        KeyCode::Char(']') => {
            state.next_project_tab();
            runtime.sync_to_root(&state.project_root);
        }
        KeyCode::Char('a') if state.focus == FocusPane::Request => match state.request_tab {
            RequestTab::Headers | RequestTab::Query => {
                if let Some(list) = state.active_kv_list_mut() {
                    list.push(KeyValue::new("", ""));
                    state.kv_state.selected_row = list.len() - 1;
                    state.kv_state.selected_col = 0;
                    load_kv_cell_into_buf(state);
                    state.active_field = RequestField::TabContent;
                    state.mode = InputMode::Insert;
                }
            }
            RequestTab::Tests => {
                state.current_request.tests.push(String::new());
                state.tests_selected = state.current_request.tests.len() - 1;
                state.tests_edit_buf.clear();
                state.active_field = RequestField::TabContent;
                state.mode = InputMode::Insert;
            }
            _ => {}
        },
        KeyCode::Char('x') if state.focus == FocusPane::Request => match state.request_tab {
            RequestTab::Headers | RequestTab::Query => {
                let row = state.kv_state.selected_row;
                if let Some(list) = state.active_kv_list_mut()
                    && let Some(item) = list.get_mut(row)
                {
                    item.enabled = !item.enabled;
                }
            }
            RequestTab::Auth if state.auth_form.kind == AuthKind::ApiKey => {
                state.auth_form.api_location = match state.auth_form.api_location {
                    ApiKeyLocation::Header => ApiKeyLocation::Query,
                    ApiKeyLocation::Query => ApiKeyLocation::Header,
                };
                state.apply_forms_to_request();
            }
            _ => {}
        },
        KeyCode::Char('d') | KeyCode::Delete => match state.focus {
            FocusPane::Collections => {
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
            FocusPane::Request => match state.request_tab {
                RequestTab::Headers | RequestTab::Query => {
                    let row = state.kv_state.selected_row;
                    if let Some(list) = state.active_kv_list_mut()
                        && row < list.len()
                    {
                        list.remove(row);
                        state.kv_state.selected_row = state.kv_state.selected_row.saturating_sub(1);
                    }
                }
                RequestTab::Tests => {
                    let idx = state.tests_selected;
                    if idx < state.current_request.tests.len() {
                        state.current_request.tests.remove(idx);
                        state.tests_selected = state.tests_selected.saturating_sub(1);
                    }
                }
                _ => {}
            },
            FocusPane::Response => {}
        },
        KeyCode::Left if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if state.show_sidebar {
                state.sidebar_pct = state.sidebar_pct.saturating_sub(3).clamp(12, 60);
            }
        }
        KeyCode::Right if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if state.show_sidebar {
                state.sidebar_pct = (state.sidebar_pct + 3).clamp(12, 60);
            }
        }
        KeyCode::Up if key.modifiers.contains(KeyModifiers::CONTROL) => {
            state.request_pct = state.request_pct.saturating_sub(3).clamp(20, 80);
        }
        KeyCode::Down if key.modifiers.contains(KeyModifiers::CONTROL) => {
            state.request_pct = (state.request_pct + 3).clamp(20, 80);
        }
        KeyCode::Char('=') => {
            state.sidebar_pct = 25;
            state.request_pct = 46;
            state.status_message = "Reset pane sizes (25% / 46%)".to_string();
        }
        KeyCode::Left | KeyCode::Char('h') if state.focus == FocusPane::Request => {
            match state.request_tab {
                RequestTab::Headers | RequestTab::Query => state.kv_state.selected_col = 0,
                RequestTab::Auth => {
                    state.auth_form.kind = state.auth_form.kind.prev();
                    state.auth_form.field_idx = 0;
                    state.apply_forms_to_request();
                }
                _ => {}
            }
        }
        KeyCode::Right | KeyCode::Char('l') if state.focus == FocusPane::Request => {
            match state.request_tab {
                RequestTab::Headers | RequestTab::Query => state.kv_state.selected_col = 1,
                RequestTab::Auth => {
                    state.auth_form.kind = state.auth_form.kind.next();
                    state.auth_form.field_idx = 0;
                    state.apply_forms_to_request();
                }
                _ => {}
            }
        }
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
            FocusPane::Request => match state.request_tab {
                RequestTab::Headers | RequestTab::Query => {
                    let len = state.active_kv_list().len();
                    if state.kv_state.selected_row + 1 < len {
                        state.kv_state.selected_row += 1;
                    }
                }
                RequestTab::Auth => {
                    let max = state.auth_form.field_count();
                    if state.auth_form.field_idx + 1 < max {
                        state.auth_form.field_idx += 1;
                    }
                }
                RequestTab::Tests => {
                    let len = state.current_request.tests.len();
                    if state.tests_selected + 1 < len {
                        state.tests_selected += 1;
                    }
                }
                RequestTab::Body => state.active_field = RequestField::TabContent,
            },
        },
        KeyCode::Char('k') | KeyCode::Up => match state.focus {
            FocusPane::Collections => {
                state.selected_entry_idx = state.selected_entry_idx.saturating_sub(1);
            }
            FocusPane::Response => {
                state.response_scroll = state.response_scroll.saturating_sub(1);
            }
            FocusPane::Request => match state.request_tab {
                RequestTab::Headers | RequestTab::Query => {
                    state.kv_state.selected_row = state.kv_state.selected_row.saturating_sub(1);
                }
                RequestTab::Auth => {
                    state.auth_form.field_idx = state.auth_form.field_idx.saturating_sub(1);
                }
                RequestTab::Tests => {
                    state.tests_selected = state.tests_selected.saturating_sub(1);
                }
                RequestTab::Body => state.active_field = RequestField::Url,
            },
        },
        KeyCode::Enter => match state.focus {
            FocusPane::Collections => state.load_selected_entry(),
            FocusPane::Request => enter_edit_on_active_field(state),
            FocusPane::Response => {}
        },
        _ => {}
    }

    Ok(())
}

fn enter_edit_on_active_field(state: &mut AppState) {
    if state.active_field == RequestField::Url {
        state.mode = InputMode::Insert;
        return;
    }
    match state.request_tab {
        RequestTab::Body => state.mode = InputMode::Insert,
        RequestTab::Headers | RequestTab::Query => {
            if !state.active_kv_list().is_empty() {
                load_kv_cell_into_buf(state);
                state.mode = InputMode::Insert;
            }
        }
        RequestTab::Auth => {
            if state.auth_form.kind != AuthKind::None {
                state.mode = InputMode::Insert;
            }
        }
        RequestTab::Tests => {
            if let Some(expr) = state.current_request.tests.get(state.tests_selected) {
                state.tests_edit_buf.set_text(expr);
                state.mode = InputMode::Insert;
            }
        }
    }
}

fn handle_modal_key(key: KeyEvent, state: &mut AppState, runtime: &mut RuntimeCtx) -> Result<()> {
    match &mut state.modal {
        ModalState::None => {}
        ModalState::EnvManager { .. } => {
            handle_env_manager_key(key, state, runtime);
        }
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
            editing,
        } => {
            let (c_idx, r_idx) = (*collection_idx, *request_idx);
            if *editing {
                match key.code {
                    KeyCode::Esc | KeyCode::Enter => *editing = false,
                    _ => apply_text_key(key, name, false),
                }
            } else {
                match key.code {
                    KeyCode::Esc => state.modal = ModalState::None,
                    KeyCode::Char('i') => *editing = true,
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
                    _ => {}
                }
            }
        }
        ModalState::NewRequest {
            name,
            collection,
            active_field,
            editing,
        } => {
            if *editing {
                match key.code {
                    KeyCode::Esc | KeyCode::Enter => *editing = false,
                    _ => {
                        let target = if *active_field == 0 { name } else { collection };
                        apply_text_key(key, target, false);
                    }
                }
            } else {
                match key.code {
                    KeyCode::Esc => state.modal = ModalState::None,
                    KeyCode::Char('1') => *active_field = 0,
                    KeyCode::Char('2') => *active_field = 1,
                    KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                        *active_field = usize::from(*active_field == 0);
                    }
                    KeyCode::Char('i') => *editing = true,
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
                            let c_idx = if let Some(idx) =
                                state.collections.iter().position(|c| c.id == col_id)
                            {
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
                            state.sync_forms_from_request();
                            state.status_message =
                                format!("Created `{}`", state.current_request.name);
                        }
                        state.modal = ModalState::None;
                    }
                    _ => {}
                }
            }
        }
        ModalState::ProjectPicker {
            cwd,
            browse_dir,
            dir_entries,
            dir_selected,
            path_input,
            recent,
            recent_selected,
            view,
            editing,
            error,
            allow_dismiss,
        } => {
            if *editing {
                match key.code {
                    KeyCode::Esc => *editing = false,
                    KeyCode::Char(' ') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        autocomplete_path(path_input);
                    }
                    KeyCode::Enter => {
                        *editing = false;
                        let chosen = PathBuf::from(path_input.as_str().trim());
                        if let Some(msg) = try_open_project(&chosen, runtime)? {
                            *error = Some(msg);
                        } else {
                            finish_open_project(state, runtime)?;
                        }
                    }
                    _ => apply_text_key(key, path_input, false),
                }
                return Ok(());
            }

            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('n') {
                let target = if *view == PickerView::Browse {
                    browse_dir.clone()
                } else {
                    cwd.clone()
                };
                let proj_name = target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("xmres-project");
                let store = ProjectStore::new(&target);
                store.init_project(proj_name)?;
                let (new_rt, loaded) = RuntimeCtx::open_dir(&target)?;
                *runtime = new_rt;
                if loaded.is_some() {
                    finish_open_project(state, runtime)?;
                } else {
                    state.modal = ModalState::None;
                }
                return Ok(());
            }

            if key.code == KeyCode::Esc {
                state.pending_save_request = None;
                if *allow_dismiss {
                    state.modal = ModalState::None;
                } else {
                    state.enter_scratchpad();
                }
                return Ok(());
            }

            if key.code == KeyCode::Char('x') {
                state.pending_save_request = None;
                state.enter_scratchpad();
                return Ok(());
            }

            // Global NORMAL-mode panel navigation inside ProjectPicker
            match key.code {
                KeyCode::Char('q') => {
                    state.should_quit = true;
                    return Ok(());
                }
                KeyCode::Char('1') => {
                    *view = PickerView::PathInput;
                    return Ok(());
                }
                KeyCode::Char('2') => {
                    *view = PickerView::Recent;
                    return Ok(());
                }
                KeyCode::Char('3') => {
                    *view = PickerView::Browse;
                    return Ok(());
                }
                KeyCode::Tab => {
                    *view = match *view {
                        PickerView::PathInput => PickerView::Recent,
                        PickerView::Recent => PickerView::Browse,
                        PickerView::Browse => PickerView::PathInput,
                    };
                    return Ok(());
                }
                KeyCode::BackTab => {
                    *view = match *view {
                        PickerView::PathInput => PickerView::Browse,
                        PickerView::Recent => PickerView::PathInput,
                        PickerView::Browse => PickerView::Recent,
                    };
                    return Ok(());
                }
                _ => {}
            }

            match *view {
                PickerView::PathInput => match key.code {
                    KeyCode::Char('i') => *editing = true,
                    KeyCode::Enter => {
                        let chosen = PathBuf::from(path_input.as_str().trim());
                        if let Some(msg) = try_open_project(&chosen, runtime)? {
                            *error = Some(msg);
                        } else {
                            finish_open_project(state, runtime)?;
                        }
                    }
                    _ => {}
                },
                PickerView::Recent => match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        *recent_selected = recent_selected.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if *recent_selected + 1 < recent.len() {
                            *recent_selected += 1;
                        }
                    }
                    KeyCode::Enter if !recent.is_empty() => {
                        let chosen = recent[*recent_selected].path.clone();
                        if let Some(msg) = try_open_project(&chosen, runtime)? {
                            *error = Some(msg);
                        } else {
                            finish_open_project(state, runtime)?;
                        }
                    }
                    _ => {}
                },
                PickerView::Browse => match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        *dir_selected = dir_selected.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if *dir_selected + 1 < dir_entries.len() {
                            *dir_selected += 1;
                        }
                    }
                    KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => {
                        if let Some(parent) = browse_dir.parent() {
                            *browse_dir = parent.to_path_buf();
                            *dir_entries = load_dir_entries(browse_dir);
                            *dir_selected = 0;
                            path_input.set_text(browse_dir.display().to_string());
                            *error = None;
                        }
                    }
                    KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                        if let Some(item) = dir_entries.get(*dir_selected).cloned() {
                            if item.is_xmres_project && key.code == KeyCode::Enter {
                                if let Some(msg) = try_open_project(&item.path, runtime)? {
                                    *error = Some(msg);
                                } else {
                                    let (proj, envs, cols) = (
                                        runtime.store.load_project()?,
                                        runtime.store.list_environments()?,
                                        runtime.store.list_collections()?,
                                    );
                                    state.open_or_switch_project(
                                        runtime.store.root().to_path_buf(),
                                        proj,
                                        envs,
                                        cols,
                                    );
                                    state.modal = ModalState::None;
                                }
                            } else {
                                *browse_dir = item.path;
                                *dir_entries = load_dir_entries(browse_dir);
                                *dir_selected = 0;
                                path_input.set_text(browse_dir.display().to_string());
                                *error = None;
                            }
                        }
                    }
                    _ => {}
                },
            }
        }
    }
    Ok(())
}

fn next_secret_source(source: SecretSource) -> SecretSource {
    match source {
        SecretSource::Auto => SecretSource::File,
        SecretSource::File => SecretSource::Keyring,
        SecretSource::Keyring => SecretSource::Env,
        SecretSource::Env => SecretSource::Auto,
    }
}

fn env_entry_keys(env: &xmres_core::Environment) -> Vec<(bool, String)> {
    let mut entries: Vec<(bool, String)> = env
        .variables
        .keys()
        .map(|k| (false, k.clone()))
        .chain(env.secrets.keys().map(|k| (true, k.clone())))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    entries
}

fn reload_environments_preserving(
    state: &mut AppState,
    runtime: &RuntimeCtx,
    prefer_active: Option<&str>,
    prefer_selected: Option<&str>,
) -> usize {
    if let Ok(envs) = runtime.store.list_environments() {
        state.environments = envs;
    }
    if let Ok(proj) = runtime.store.load_project() {
        state.project = proj;
    }
    if state.environments.is_empty() {
        state.active_env_idx = 0;
        return 0;
    }
    if let Some(name) = prefer_active
        && let Some(idx) = state.environments.iter().position(|e| e.name == name)
    {
        state.active_env_idx = idx;
    } else {
        state.active_env_idx = state.active_env_idx.min(state.environments.len() - 1);
    }
    if let Some(name) = prefer_selected
        && let Some(idx) = state.environments.iter().position(|e| e.name == name)
    {
        return idx;
    }
    state.active_env_idx.min(state.environments.len() - 1)
}

fn handle_env_manager_key(key: KeyEvent, state: &mut AppState, runtime: &mut RuntimeCtx) {
    let ModalState::EnvManager {
        mut env_selected,
        mut entry_selected,
        mut focus,
        mut sub_modal,
        mut error,
    } = std::mem::replace(&mut state.modal, ModalState::None)
    else {
        return;
    };

    if !state.environments.is_empty() {
        env_selected = env_selected.min(state.environments.len() - 1);
    } else {
        env_selected = 0;
    }

    match &mut sub_modal {
        EnvManagerSubModal::None => {
            error = None;
            let entry_count = state
                .environments
                .get(env_selected)
                .map(|e| e.variables.len() + e.secrets.len())
                .unwrap_or(0);
            if entry_count > 0 {
                entry_selected = entry_selected.min(entry_count - 1);
            } else {
                entry_selected = 0;
            }

            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    state.modal = ModalState::None;
                    return;
                }
                KeyCode::Tab | KeyCode::BackTab => {
                    focus = match focus {
                        EnvManagerFocus::EnvList => EnvManagerFocus::Entries,
                        EnvManagerFocus::Entries => EnvManagerFocus::EnvList,
                    };
                }
                KeyCode::Left | KeyCode::Char('h') => focus = EnvManagerFocus::EnvList,
                KeyCode::Right | KeyCode::Char('l') => focus = EnvManagerFocus::Entries,
                KeyCode::Up | KeyCode::Char('k') => match focus {
                    EnvManagerFocus::EnvList => {
                        env_selected = env_selected.saturating_sub(1);
                        entry_selected = 0;
                    }
                    EnvManagerFocus::Entries => {
                        entry_selected = entry_selected.saturating_sub(1);
                    }
                },
                KeyCode::Down | KeyCode::Char('j') => match focus {
                    EnvManagerFocus::EnvList => {
                        if env_selected + 1 < state.environments.len() {
                            env_selected += 1;
                            entry_selected = 0;
                        }
                    }
                    EnvManagerFocus::Entries => {
                        if entry_selected + 1 < entry_count {
                            entry_selected += 1;
                        }
                    }
                },
                _ => match focus {
                    EnvManagerFocus::EnvList => match key.code {
                        KeyCode::Enter => {
                            if let Some(env) = state.environments.get(env_selected) {
                                state.active_env_idx = env_selected;
                                state.status_message = format!("Environment: {}", env.name);
                            }
                            state.modal = ModalState::None;
                            return;
                        }
                        KeyCode::Char('n') | KeyCode::Char('a') => {
                            sub_modal = EnvManagerSubModal::CreateEnv {
                                name: TextBuffer::from_text(""),
                            };
                        }
                        KeyCode::Char('r') | KeyCode::Char('R') => {
                            if let Some(env) = state.environments.get(env_selected) {
                                sub_modal = EnvManagerSubModal::RenameEnv {
                                    old_name: env.name.clone(),
                                    name: TextBuffer::from_text(&env.name),
                                };
                            }
                        }
                        KeyCode::Char('d') => {
                            if state.environments.len() <= 1 {
                                error = Some(
                                    "Cannot delete the last remaining environment".to_string(),
                                );
                            } else if let Some(env) = state.environments.get(env_selected) {
                                sub_modal = EnvManagerSubModal::ConfirmDeleteEnv {
                                    name: env.name.clone(),
                                };
                            }
                        }
                        KeyCode::Char('D') | KeyCode::Char('*') => {
                            if let Some(env) = state.environments.get(env_selected) {
                                let name = env.name.clone();
                                match runtime.store.set_default_environment(&name) {
                                    Ok(cfg) => {
                                        state.project = cfg;
                                        state.status_message =
                                            format!("Default environment set to `{name}`");
                                    }
                                    Err(e) => error = Some(e.to_string()),
                                }
                            }
                        }
                        _ => {}
                    },
                    EnvManagerFocus::Entries => match key.code {
                        KeyCode::Char('a') => {
                            if !state.environments.is_empty() {
                                sub_modal = EnvManagerSubModal::EditVar {
                                    original_key: None,
                                    key: TextBuffer::from_text(""),
                                    value: TextBuffer::from_text(""),
                                    active_field: 0,
                                };
                            }
                        }
                        KeyCode::Char('s') => {
                            if !state.environments.is_empty() {
                                sub_modal = EnvManagerSubModal::EditSecret {
                                    original_key: None,
                                    key: TextBuffer::from_text(""),
                                    value: TextBuffer::from_text(""),
                                    source: SecretSource::Auto,
                                    active_field: 0,
                                };
                            }
                        }
                        KeyCode::Enter | KeyCode::Char('e') => {
                            if let Some(env) = state.environments.get(env_selected) {
                                let entries = env_entry_keys(env);
                                if let Some((is_secret, k)) = entries.get(entry_selected) {
                                    if *is_secret {
                                        let src = env
                                            .secrets
                                            .get(k)
                                            .map(|r| r.source)
                                            .unwrap_or(SecretSource::Auto);
                                        sub_modal = EnvManagerSubModal::EditSecret {
                                            original_key: Some(k.clone()),
                                            key: TextBuffer::from_text(k),
                                            value: TextBuffer::from_text(""),
                                            source: src,
                                            active_field: 1,
                                        };
                                    } else {
                                        let val = env.variables.get(k).cloned().unwrap_or_default();
                                        sub_modal = EnvManagerSubModal::EditVar {
                                            original_key: Some(k.clone()),
                                            key: TextBuffer::from_text(k),
                                            value: TextBuffer::from_text(val),
                                            active_field: 1,
                                        };
                                    }
                                }
                            }
                        }
                        KeyCode::Char('d') => {
                            if let Some(env) = state.environments.get(env_selected) {
                                let entries = env_entry_keys(env);
                                if let Some((is_secret, k)) = entries.get(entry_selected) {
                                    sub_modal = EnvManagerSubModal::ConfirmDeleteEntry {
                                        is_secret: *is_secret,
                                        key: k.clone(),
                                    };
                                }
                            }
                        }
                        _ => {}
                    },
                },
            }
        }
        EnvManagerSubModal::CreateEnv { name } => match key.code {
            KeyCode::Esc => sub_modal = EnvManagerSubModal::None,
            KeyCode::Enter => {
                let new_name = name.as_str().trim().to_string();
                if new_name.is_empty() {
                    error = Some("Environment name cannot be empty".into());
                } else if state.environments.iter().any(|e| e.name == new_name) {
                    error = Some(format!("Environment `{new_name}` already exists"));
                } else {
                    let active_name = state.active_environment().map(|e| e.name.clone());
                    let new_env = xmres_core::Environment {
                        name: new_name.clone(),
                        ..Default::default()
                    };
                    match runtime.store.save_environment(&new_env) {
                        Ok(()) => {
                            env_selected = reload_environments_preserving(
                                state,
                                runtime,
                                active_name.as_deref(),
                                Some(&new_name),
                            );
                            entry_selected = 0;
                            sub_modal = EnvManagerSubModal::None;
                            state.status_message = format!("Created environment `{new_name}`");
                        }
                        Err(e) => error = Some(e.to_string()),
                    }
                }
            }
            _ => apply_text_key(key, name, false),
        },
        EnvManagerSubModal::RenameEnv { old_name, name } => match key.code {
            KeyCode::Esc => sub_modal = EnvManagerSubModal::None,
            KeyCode::Enter => {
                let new_name = name.as_str().trim().to_string();
                let active_name = state.active_environment().map(|e| e.name.clone());
                let old = old_name.clone();
                match runtime.store.rename_environment(&old, &new_name) {
                    Ok(renamed) => {
                        if let Err(e) = runtime.secret_store.rename_env(&old, &renamed.name) {
                            error = Some(e.to_string());
                        }
                        let prefer_active = if active_name.as_deref() == Some(old.as_str()) {
                            Some(renamed.name.as_str())
                        } else {
                            active_name.as_deref()
                        };
                        env_selected = reload_environments_preserving(
                            state,
                            runtime,
                            prefer_active,
                            Some(&renamed.name),
                        );
                        sub_modal = EnvManagerSubModal::None;
                        state.status_message =
                            format!("Renamed `{old}` -> `{}`", renamed.name);
                    }
                    Err(e) => error = Some(e.to_string()),
                }
            }
            _ => apply_text_key(key, name, false),
        },
        EnvManagerSubModal::ConfirmDeleteEnv { name } => match key.code {
            KeyCode::Char('n') | KeyCode::Esc => sub_modal = EnvManagerSubModal::None,
            KeyCode::Char('y') | KeyCode::Enter => {
                let target = name.clone();
                let active_name = state.active_environment().map(|e| e.name.clone());
                match runtime.store.delete_environment(&target) {
                    Ok(()) => {
                        let _ = runtime.secret_store.delete_env(&target);
                        let prefer_active = active_name
                            .as_deref()
                            .filter(|n| *n != target.as_str());
                        env_selected =
                            reload_environments_preserving(state, runtime, prefer_active, None);
                        entry_selected = 0;
                        sub_modal = EnvManagerSubModal::None;
                        state.status_message = format!("Deleted environment `{target}`");
                    }
                    Err(e) => {
                        error = Some(e.to_string());
                        sub_modal = EnvManagerSubModal::None;
                    }
                }
            }
            _ => {}
        },
        EnvManagerSubModal::EditVar {
            original_key,
            key: key_buf,
            value: val_buf,
            active_field,
        } => match key.code {
            KeyCode::Esc => sub_modal = EnvManagerSubModal::None,
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                *active_field = (*active_field + 1) % 2;
            }
            KeyCode::Enter => {
                let new_key = key_buf.as_str().trim().to_string();
                let new_val = val_buf.as_str().to_string();
                if new_key.is_empty() {
                    error = Some("Variable key cannot be empty".into());
                } else if let Some(env) = state.environments.get_mut(env_selected) {
                    if let Some(orig) = original_key.as_ref()
                        && orig != &new_key
                    {
                        env.variables.remove(orig);
                    }
                    env.variables.insert(new_key.clone(), new_val);
                    match runtime.store.save_environment(env) {
                        Ok(()) => {
                            sub_modal = EnvManagerSubModal::None;
                            state.status_message = format!("Saved variable `{new_key}`");
                        }
                        Err(e) => error = Some(e.to_string()),
                    }
                }
            }
            _ => {
                if *active_field == 0 {
                    apply_text_key(key, key_buf, false);
                } else {
                    apply_text_key(key, val_buf, false);
                }
            }
        },
        EnvManagerSubModal::EditSecret {
            original_key,
            key: key_buf,
            value: val_buf,
            source,
            active_field,
        } => match key.code {
            KeyCode::Esc => sub_modal = EnvManagerSubModal::None,
            KeyCode::Tab | KeyCode::Down => {
                *active_field = (*active_field + 1) % 3;
            }
            KeyCode::BackTab | KeyCode::Up => {
                *active_field = (*active_field + 2) % 3;
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if *active_field == 2 => {
                *source = next_secret_source(*source);
            }
            KeyCode::Enter => {
                let new_key = key_buf.as_str().trim().to_string();
                let new_val = val_buf.as_str().to_string();
                if new_key.is_empty() {
                    error = Some("Secret key cannot be empty".into());
                } else if let Some(env) = state.environments.get_mut(env_selected) {
                    if let Some(orig) = original_key.as_ref()
                        && orig != &new_key
                    {
                        env.secrets.remove(orig);
                        let _ = runtime.secret_store.remove_local(&env.name, orig);
                    }
                    env.secrets.insert(
                        new_key.clone(),
                        SecretRef {
                            source: *source,
                            key: None,
                        },
                    );
                    let mut save_err = runtime
                        .store
                        .save_environment(env)
                        .err()
                        .map(|e| e.to_string());
                    if save_err.is_none() && !new_val.is_empty() {
                        let res = match *source {
                            SecretSource::Keyring => {
                                runtime
                                    .secret_store
                                    .set_keyring(&env.name, &new_key, &new_val)
                            }
                            SecretSource::Auto | SecretSource::File => {
                                runtime.secret_store.set_local(&env.name, &new_key, &new_val)
                            }
                            SecretSource::Env => Ok(()),
                        };
                        if let Err(e) = res {
                            save_err = Some(e.to_string());
                        }
                    }
                    if let Some(e) = save_err {
                        error = Some(e);
                    } else {
                        sub_modal = EnvManagerSubModal::None;
                        state.status_message = format!("Saved secret `{new_key}`");
                    }
                }
            }
            _ => {
                if *active_field == 0 {
                    apply_text_key(key, key_buf, false);
                } else if *active_field == 1 {
                    apply_text_key(key, val_buf, false);
                }
            }
        },
        EnvManagerSubModal::ConfirmDeleteEntry { is_secret, key: k } => match key.code {
            KeyCode::Char('n') | KeyCode::Esc => sub_modal = EnvManagerSubModal::None,
            KeyCode::Char('y') | KeyCode::Enter => {
                let target_key = k.clone();
                let was_secret = *is_secret;
                if let Some(env) = state.environments.get_mut(env_selected) {
                    if was_secret {
                        env.secrets.remove(&target_key);
                        let _ = runtime.secret_store.remove_local(&env.name, &target_key);
                    } else {
                        env.variables.remove(&target_key);
                    }
                    match runtime.store.save_environment(env) {
                        Ok(()) => {
                            entry_selected = entry_selected.saturating_sub(1);
                            sub_modal = EnvManagerSubModal::None;
                            state.status_message = format!("Removed `{target_key}`");
                        }
                        Err(e) => {
                            error = Some(e.to_string());
                            sub_modal = EnvManagerSubModal::None;
                        }
                    }
                }
            }
            _ => {}
        },
    }

    state.modal = ModalState::EnvManager {
        env_selected,
        entry_selected,
        focus,
        sub_modal,
        error,
    };
}

fn finish_open_project(state: &mut AppState, runtime: &mut RuntimeCtx) -> Result<()> {
    let proj = runtime.store.load_project()?;
    let envs = runtime.store.list_environments()?;
    let cols = runtime.store.list_collections()?;
    state.open_or_switch_project(runtime.store.root().to_path_buf(), proj, envs, cols);
    state.modal = ModalState::None;

    if let Some(mut req) = state.pending_save_request.take() {
        if req.id == "new-request" {
            let count = state.flattened_entries().len() + 1;
            req.id = format!("req-{count}");
            req.name = format!("Request {count}");
        }
        if state.collections.is_empty() {
            state.collections.push(Collection {
                id: "default".to_string(),
                name: "Default".to_string(),
                description: None,
                requests: Vec::new(),
            });
        }
        let col = &mut state.collections[0];
        col.requests.push(req.clone());
        runtime.store.save_collection(col)?;
        let col_name = col.name.clone();
        state.current_collection_idx = Some(0);
        state.current_request = req;
        state.sync_forms_from_request();
        state.status_message = format!("Saved `{}` to `{col_name}`", state.current_request.name);
    }
    Ok(())
}

fn try_open_project(chosen_path: &Path, runtime: &mut RuntimeCtx) -> Result<Option<String>> {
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
        PaletteAction::ToggleSidebar => {
            state.show_sidebar = !state.show_sidebar;
            if !state.show_sidebar && state.focus == FocusPane::Collections {
                state.focus = FocusPane::Request;
            }
        }
        PaletteAction::OpenProject => {
            let cwd = runtime.store.root().to_path_buf();
            let recent = runtime.recent_store.list();
            let view = if recent.is_empty() {
                PickerView::Browse
            } else {
                PickerView::Recent
            };
            state.modal = ModalState::ProjectPicker {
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
                allow_dismiss: state.project_loaded,
            };
        }
        PaletteAction::ManageEnvironments => state.open_env_manager(),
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
                editing: false,
            };
        }
        PaletteAction::RenameRequest => {
            let entries = state.flattened_entries();
            if let Some(entry) = entries.get(state.selected_entry_idx) {
                state.modal = ModalState::RenameRequest {
                    collection_idx: entry.collection_idx,
                    request_idx: entry.request_idx,
                    name: TextBuffer::from_text(&entry.request.name),
                    editing: false,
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
            state.apply_forms_to_request();
            if !state.project_loaded {
                state.pending_save_request = Some(state.current_request.clone());
                let cwd =
                    std::env::current_dir().unwrap_or_else(|_| runtime.store.root().to_path_buf());
                let recent = runtime.recent_store.list();
                let view = if recent.is_empty() {
                    PickerView::Browse
                } else {
                    PickerView::Recent
                };
                state.modal = ModalState::ProjectPicker {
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
                    allow_dismiss: true,
                };
                return Ok(());
            }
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
            state.status_message = format!("Saved `{}`", state.current_request.name);
        }
        PaletteAction::OpenExternalEditor => {
            let is_response = state.focus == FocusPane::Response;
            let (content, ext) = if is_response {
                response_plain_text(state)
            } else {
                (state.body_buf.as_str().to_string(), "json")
            };
            disable_raw_mode()?;
            execute!(
                terminal.backend_mut(),
                LeaveAlternateScreen,
                DisableMouseCapture
            )?;
            let edited = edit_in_external_editor(&content, ext);
            enable_raw_mode()?;
            execute!(
                terminal.backend_mut(),
                EnterAlternateScreen,
                EnableMouseCapture
            )?;
            terminal.clear()?;

            match edited {
                Ok(updated) => {
                    if is_response {
                        state.status_message = "Closed response in $EDITOR".to_string();
                    } else {
                        state.body_buf.set_text(updated);
                        state.apply_forms_to_request();
                        state.status_message = "Updated body from $EDITOR".to_string();
                    }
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
                state.status_message = "Cancelled".to_string();
            }
        }
        PaletteAction::SendRequest => {
            state.apply_forms_to_request();
            let mut ctx = VariableContext::new();
            let mut resolved_secrets = Vec::new();
            let mut missing_secrets = Vec::new();
            if let Some(env) = state.active_environment() {
                ctx.extend(env.variables.clone());
                for (name, sref) in &env.secrets {
                    match runtime.secret_store.resolve(&env.name, name, sref) {
                        Ok(Some(val)) => {
                            resolved_secrets.push(val.clone());
                            ctx.insert(name.clone(), val);
                        }
                        Ok(None) => {
                            missing_secrets.push((name.clone(), sref.source));
                        }
                        Err(e) => {
                            state.status_message =
                                format!("Secret `{name}` error: {e}");
                            return Ok(());
                        }
                    }
                }
            }

            let resolved = match ctx.resolve_request(&state.current_request) {
                Ok(r) => r,
                Err(e) => {
                    let msg = e.to_string();
                    let env_name = state
                        .active_environment()
                        .map(|ev| ev.name.as_str())
                        .unwrap_or("default");
                    let hinted = missing_secrets.iter().find(|(k, _)| {
                        msg.contains(&format!("{{{{{k}}}}}"))
                            || msg.contains(&format!("{{{{env.{k}}}}}"))
                    });
                    state.status_message = if let Some((k, src)) = hinted {
                        format!(
                            "Secret `{k}` in `{env_name}` has no value ({src:?}) — press E to set it"
                        )
                    } else {
                        format!("Variable error: {msg}")
                    };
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
            let project_root = state.project_root.clone();
            let tx = tx.clone();

            tokio::spawn(async move {
                let mut result = client.execute(&resolved, timeout_ms, cancel).await;
                result.assertions = evaluate_assertions(&tests, result.response.as_ref());
                let _ = tx.send(AsyncEvent::RequestFinished {
                    project_root,
                    result,
                    secrets: resolved_secrets,
                });
            });
        }
    }

    Ok(())
}
