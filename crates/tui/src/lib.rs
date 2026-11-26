//! Terminal UI frontend for `xmres`.

pub mod editor;
pub mod state;
pub mod ui;

use std::io;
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
    Collection, ExecutionResult, RequestSpec, VariableContext, testing::evaluate_assertions,
};
use xmres_http_client::HttpClient;
use xmres_secrets::{CompositeSecretStore, SecretStore};
use xmres_storage::{ProjectStore, history::HistoryStore};

use crate::editor::edit_in_external_editor;
use crate::state::{AppState, FocusPane, InputMode, PaletteAction, RequestField, RequestTab};

enum AsyncEvent {
    RequestFinished {
        result: ExecutionResult,
        secrets: Vec<String>,
    },
}

pub async fn run() -> Result<()> {
    let cwd = std::env::current_dir()?;
    let store = ProjectStore::new(&cwd);
    if !store.is_initialized() {
        let name = cwd
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("xmres-project");
        store.init_project(name)?;
    }

    let project = store.load_project()?;
    let environments = store.list_environments()?;
    let collections = store.list_collections()?;

    let mut state = AppState::new(project, environments, collections);
    let client = HttpClient::new();
    let secret_store = CompositeSecretStore::new(store.xmres_dir());
    let history_store = HistoryStore::open(&store.history_db_path())?;

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = run_event_loop(
        &mut terminal,
        &mut state,
        &client,
        &store,
        &secret_store,
        &history_store,
    )
    .await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    store: &ProjectStore,
    secret_store: &CompositeSecretStore,
    history_store: &HistoryStore,
) -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<AsyncEvent>();
    let mut active_cancel: Option<CancellationToken> = None;

    while !state.should_quit {
        terminal.draw(|f| ui::draw(f, state))?;

        while let Ok(ev) = rx.try_recv() {
            match ev {
                AsyncEvent::RequestFinished { result, secrets } => {
                    let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
                    let _ = history_store.record(&result, &secret_refs);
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
                store,
                secret_store,
                &tx,
                &mut active_cancel,
            )?;
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_key(
    key: KeyEvent,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    store: &ProjectStore,
    secret_store: &CompositeSecretStore,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
    active_cancel: &mut Option<CancellationToken>,
) -> Result<()> {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
        state.mode = InputMode::CommandPalette;
        state.palette_query.clear();
        state.palette_selected = 0;
        return Ok(());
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
                    execute_action(
                        action,
                        terminal,
                        state,
                        client,
                        store,
                        secret_store,
                        tx,
                        active_cancel,
                    )?;
                }
            }
            _ => {}
        },
        InputMode::Insert => match key.code {
            KeyCode::Esc => {
                state.apply_tab_buffer_to_request();
                state.mode = InputMode::Normal;
            }
            KeyCode::Enter => {
                if state.active_field == RequestField::Url {
                    state.mode = InputMode::Normal;
                } else {
                    state.tab_editor_buf.push('\n');
                    state.apply_tab_buffer_to_request();
                }
            }
            KeyCode::Backspace => match state.active_field {
                RequestField::Url => {
                    state.current_request.url.pop();
                }
                RequestField::BodyOrTabText => {
                    state.tab_editor_buf.pop();
                    state.apply_tab_buffer_to_request();
                }
            },
            KeyCode::Char(c) => match state.active_field {
                RequestField::Url => state.current_request.url.push(c),
                RequestField::BodyOrTabText => {
                    state.tab_editor_buf.push(c);
                    state.apply_tab_buffer_to_request();
                }
            },
            _ => {}
        },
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
            KeyCode::Char('r') => {
                execute_action(
                    PaletteAction::SendRequest,
                    terminal,
                    state,
                    client,
                    store,
                    secret_store,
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
                    store,
                    secret_store,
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
                    store,
                    secret_store,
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
                    store,
                    secret_store,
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
                    store,
                    secret_store,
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

fn switch_request_tab(state: &mut AppState, tab: RequestTab) {
    state.apply_tab_buffer_to_request();
    state.request_tab = tab;
    state.sync_tab_buffer_from_request();
}

#[allow(clippy::too_many_arguments)]
fn execute_action(
    action: PaletteAction,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    client: &HttpClient,
    store: &ProjectStore,
    secret_store: &CompositeSecretStore,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
    active_cancel: &mut Option<CancellationToken>,
) -> Result<()> {
    match action {
        PaletteAction::Quit => state.should_quit = true,
        PaletteAction::CycleEnvironment => state.cycle_environment(),
        PaletteAction::ShowCurl => {
            state.response_tab = crate::state::ResponseTab::Curl;
            state.focus = FocusPane::Response;
        }
        PaletteAction::NewRequest => {
            let count = state.flattened_entries().len() + 1;
            state.current_request = RequestSpec {
                id: format!("req-{count}"),
                name: format!("Request {count}"),
                url: "{{base_url}}/".to_string(),
                ..Default::default()
            };
            state.sync_tab_buffer_from_request();
            state.status_message = "Created new request draft".to_string();
        }
        PaletteAction::SaveRequest => {
            state.apply_tab_buffer_to_request();
            if state.collections.is_empty() {
                state.collections.push(Collection {
                    id: "default".to_string(),
                    name: "Default".to_string(),
                    description: None,
                    requests: Vec::new(),
                });
            }
            let col = &mut state.collections[0];
            if let Some(existing) = col
                .requests
                .iter_mut()
                .find(|r| r.id == state.current_request.id)
            {
                *existing = state.current_request.clone();
            } else {
                col.requests.push(state.current_request.clone());
            }
            store.save_collection(col)?;
            state.status_message =
                format!("Saved `{}` to `{}`", state.current_request.name, col.name);
        }
        PaletteAction::OpenExternalEditor => {
            disable_raw_mode()?;
            execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
            let edited = edit_in_external_editor(&state.tab_editor_buf, "json");
            enable_raw_mode()?;
            execute!(terminal.backend_mut(), EnterAlternateScreen)?;
            terminal.clear()?;

            match edited {
                Ok(content) => {
                    state.tab_editor_buf = content;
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
                    if let Ok(Some(val)) = secret_store.resolve(&env.name, name, sref) {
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
