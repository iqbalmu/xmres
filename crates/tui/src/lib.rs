//! Terminal UI frontend for `xmres`.

pub mod clipboard;
pub mod editor;
pub mod events;
pub mod json_hl;
pub mod state;
pub mod text_edit;
pub mod theme;
pub mod views;

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;
use xmres_core::ProjectConfig;
use xmres_http_client::HttpClient;
use xmres_storage::session::{SavedSession, SavedTabState, SessionStore};

use crate::events::actions::{AsyncEvent, RuntimeCtx};
use crate::events::mouse::handle_mouse;
use crate::events::{handle_key, handle_paste};
use crate::state::AppState;
use crate::theme::ThemeKind;

static KEYBOARD_ENHANCEMENT_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_keyboard_enhancement_active() -> bool {
    KEYBOARD_ENHANCEMENT_ACTIVE.load(Ordering::Relaxed)
}

pub(crate) fn push_keyboard_enhancement(writer: &mut impl io::Write) -> io::Result<()> {
    if crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false) {
        execute!(
            writer,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
        KEYBOARD_ENHANCEMENT_ACTIVE.store(true, Ordering::Relaxed);
    }
    Ok(())
}

pub(crate) fn pop_keyboard_enhancement(writer: &mut impl io::Write) -> io::Result<()> {
    if KEYBOARD_ENHANCEMENT_ACTIVE.swap(false, Ordering::Relaxed) {
        execute!(writer, PopKeyboardEnhancementFlags)?;
    }
    Ok(())
}

fn install_terminal_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = pop_keyboard_enhancement(&mut stdout);
        let _ = execute!(
            stdout,
            LeaveAlternateScreen,
            DisableMouseCapture,
            DisableBracketedPaste
        );
        prev(info);
    }));
}

pub async fn run(initial_path: Option<PathBuf>) -> Result<()> {
    install_terminal_panic_hook();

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
        state.theme_kind = ThemeKind::resolve_initial(sess.theme.as_deref());
        for saved_tab in &sess.tabs {
            if let Ok((_, Some((proj, envs, cols)))) = RuntimeCtx::open_dir(&saved_tab.root) {
                state.open_or_switch_project(saved_tab.root.clone(), proj, envs, cols);
                let tab = state.tab_mut();
                if let Some(env_name) = &saved_tab.active_env
                    && let Some(idx) = tab.environments.iter().position(|e| &e.name == env_name)
                {
                    tab.active_env_idx = idx;
                }
                if let Some(req_id) = &saved_tab.selected_request_id {
                    tab.select_request_by_id(req_id);
                }
                if let Some(draft) = &saved_tab.draft_request {
                    tab.current_request = draft.clone();
                    tab.sync_forms_from_request();
                }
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
        let root = state.tab().root.clone();
        runtime.sync_to_root(&root);
    } else if !explicit_arg && !state.tabs.is_empty() {
        let idx = saved_session
            .as_ref()
            .map(|s| s.active_tab_idx.min(state.tabs.len() - 1))
            .unwrap_or(0);
        state.active_tab_idx = idx;
        let root = state.tab().root.clone();
        runtime.sync_to_root(&root);
    } else if !explicit_arg && let Some(scratch) = saved_session.and_then(|s| s.scratchpad_request)
    {
        state.scratchpad.current_request = scratch.clone();
        state.scratchpad.saved_snapshot = scratch;
        state.scratchpad.sync_forms_from_request();
        state.enter_scratchpad();
    } else {
        let recent = runtime.recent_store.list();
        state.open_project_picker(target_dir.clone(), recent, false);
    }

    let client = HttpClient::new();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    let _ = push_keyboard_enhancement(&mut stdout);
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = run_event_loop(&mut terminal, &mut state, &client, &mut runtime).await;

    let _ = pop_keyboard_enhancement(terminal.backend_mut());
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste
    )?;
    terminal.show_cursor()?;

    save_session_state(&mut state, &session_store);

    res
}

fn save_session_state(state: &mut AppState, session_store: &SessionStore) {
    state.tab_mut().apply_forms_to_request();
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
    let scratchpad_request = if state.tabs.is_empty() {
        Some(state.scratchpad.current_request.clone())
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
        theme: Some(state.theme_kind.as_str().to_string()),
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

    // Offload blocking crossterm event polling to a dedicated blocking task so Tokio workers stay free.
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<Event>();
    let input_stop = tokio_util::sync::CancellationToken::new();
    let input_stop_clone = input_stop.clone();
    tokio::task::spawn_blocking(move || {
        while !input_stop_clone.is_cancelled() {
            if let Ok(true) = event::poll(Duration::from_millis(50))
                && let Ok(ev) = event::read()
                && ev_tx.send(ev).is_err()
            {
                break;
            }
        }
    });

    let mut last_spinner_tick = Instant::now();
    state.dirty_render = true;

    while !state.should_quit {
        if state.dirty_render {
            terminal.draw(|f| views::draw(f, state))?;
            state.dirty_render = false;
        }

        let loading = state.any_tab_loading();

        tokio::select! {
            Some(ev) = rx.recv() => {
                handle_async_event(ev, state);
                state.dirty_render = true;
            }
            Some(term_ev) = ev_rx.recv() => {
                match term_ev {
                    Event::Key(key) => {
                        handle_key(key, Some(terminal), state, client, runtime, &tx)?;
                        state.dirty_render = true;
                    }
                    Event::Mouse(mouse) => {
                        handle_mouse(mouse, Some(terminal), state, client, runtime, &tx)?;
                        state.dirty_render = true;
                    }
                    Event::Paste(text) => {
                        handle_paste(&text, state);
                        state.dirty_render = true;
                    }
                    Event::Resize(_, _) => {
                        state.dirty_render = true;
                    }
                    _ => {}
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(100)), if loading => {
                if last_spinner_tick.elapsed() >= Duration::from_millis(95) {
                    state.spinner_tick = state.spinner_tick.wrapping_add(1);
                    last_spinner_tick = Instant::now();
                    state.dirty_render = true;
                }
            }
        }
    }

    input_stop.cancel();
    Ok(())
}

fn handle_async_event(ev: AsyncEvent, state: &mut AppState) {
    match ev {
        AsyncEvent::RequestFinished {
            project_root,
            result,
            secrets,
            extracted,
        } => {
            let active_root = state.tab().root.clone();
            if project_root == active_root {
                let extracted_suffix = if extracted.is_empty() {
                    String::new()
                } else {
                    let keys: Vec<&str> = extracted.keys().map(String::as_str).collect();
                    format!(" • Extracted: {}", keys.join(", "))
                };
                let status_msg = if let Some(err) = &result.error {
                    (format!("Error: {err}"), true)
                } else if let Some(resp) = &result.response {
                    let trunc = if resp.truncated { " [truncated]" } else { "" };
                    (
                        format!(
                            "{} {} in {}ms ({}){trunc}{extracted_suffix}",
                            resp.status,
                            resp.status_text,
                            resp.duration_ms,
                            xmres_core::format_bytes(resp.size_bytes)
                        ),
                        false,
                    )
                } else {
                    ("Done".to_string(), false)
                };

                let tab = state.tab_mut();
                tab.is_loading = false;
                tab.loading_started = None;
                tab.cancel_token = None;
                tab.response_scroll = 0;
                tab.chained_vars.extend(extracted);
                tab.last_result = Some(result);
                tab.last_secrets = secrets;
                tab.invalidate_response_cache();

                if status_msg.1 {
                    state.set_error_status(status_msg.0);
                } else {
                    state.set_status(status_msg.0);
                }
            } else if let Some(tab) = state.tabs.iter_mut().find(|t| t.root == project_root) {
                tab.is_loading = false;
                tab.loading_started = None;
                tab.cancel_token = None;
                tab.response_scroll = 0;
                tab.chained_vars.extend(extracted);
                tab.last_result = Some(result);
                tab.last_secrets = secrets;
                tab.invalidate_response_cache();
            }
        }
    }
}
