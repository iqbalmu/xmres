use std::io;
use std::path::PathBuf;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;
use xmres_core::{Collection, Environment, RequestSpec, SecretRef, SecretSource};
use xmres_http_client::HttpClient;
use xmres_storage::ProjectStore;
use xmres_storage::history::HistoryStore;

use crate::events::actions::{
    AsyncEvent, RuntimeCtx, execute_action, finish_open_project, load_history_entry_into_editor,
    make_slug, perform_pending_action, save_active_request, try_open_project,
};
use crate::events::apply_text_key;
use crate::state::{
    AppState, EnvManagerFocus, EnvManagerSubModal, ModalState, PaletteAction, PickerView,
    autocomplete_path, load_dir_entries, sorted_env_entries,
};
use crate::text_edit::TextBuffer;

pub fn handle_modal_key(
    key: KeyEvent,
    terminal: Option<&mut Terminal<CrosstermBackend<io::Stdout>>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> Result<()> {
    match &mut state.modal {
        ModalState::None => {}
        ModalState::EnvManager { .. } => {
            handle_env_manager_key(key, state, runtime);
        }
        ModalState::Help { scroll } => match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter => {
                state.modal = ModalState::None;
            }
            KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
            KeyCode::PageDown => *scroll = scroll.saturating_add(10),
            KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
            KeyCode::Home | KeyCode::Char('g') => *scroll = 0,
            _ => {}
        },
        ModalState::ResponseCompare { scroll, .. } => match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter => {
                state.modal = ModalState::None;
            }
            KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
            KeyCode::PageDown => *scroll = scroll.saturating_add(10),
            KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
            KeyCode::Home | KeyCode::Char('g') => *scroll = 0,
            _ => {}
        },
        ModalState::ApiDiff {
            old_path,
            new_path,
            active_field,
            editing,
            report,
            error,
            scroll,
        } => {
            if *editing {
                match key.code {
                    KeyCode::Esc => *editing = false,
                    KeyCode::Tab | KeyCode::BackTab => {
                        *active_field = (*active_field + 1) % 2;
                    }
                    KeyCode::Enter => {
                        let root = runtime.service.root();
                        let p1 = std::path::PathBuf::from(old_path.as_str().trim());
                        let p2 = std::path::PathBuf::from(new_path.as_str().trim());
                        let r1 = if p1.is_absolute() { p1 } else { root.join(p1) };
                        let r2 = if p2.is_absolute() { p2 } else { root.join(p2) };
                        match (std::fs::read_to_string(&r1), std::fs::read_to_string(&r2)) {
                            (Ok(s1), Ok(s2)) => {
                                match (
                                    xmres_core::openapi::parse_openapi(&s1),
                                    xmres_core::openapi::parse_openapi(&s2),
                                ) {
                                    (Ok(o1), Ok(o2)) => {
                                        *report = Some(xmres_core::openapi_diff::diff_openapi(&o1, &o2));
                                        *error = None;
                                        *editing = false;
                                        *scroll = 0;
                                    }
                                    (Err(e), _) | (_, Err(e)) => {
                                        *error = Some(e.to_string());
                                    }
                                }
                            }
                            (Err(e), _) => *error = Some(format!("{}: {e}", r1.display())),
                            (_, Err(e)) => *error = Some(format!("{}: {e}", r2.display())),
                        }
                    }
                    _ => {
                        let target = if *active_field == 0 { old_path } else { new_path };
                        apply_text_key(key, target, false);
                    }
                }
            } else {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => state.modal = ModalState::None,
                    KeyCode::Char('i') | KeyCode::Tab => *editing = true,
                    KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
                    KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                    KeyCode::PageDown => *scroll = scroll.saturating_add(10),
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                    _ => {}
                }
            }
        }
        ModalState::OpenApiExplorer {
            spec_path,
            editing_path,
            endpoints,
            selected,
            filter,
            filtering,
            error,
        } => {
            if *editing_path {
                match key.code {
                    KeyCode::Esc => {
                        if endpoints.is_empty() {
                            state.modal = ModalState::None;
                        } else {
                            *editing_path = false;
                        }
                    }
                    KeyCode::Enter => {
                        let root = runtime.service.root();
                        let p = std::path::PathBuf::from(spec_path.as_str().trim());
                        let full = if p.is_absolute() { p } else { root.join(p) };
                        match std::fs::read_to_string(&full)
                            .map_err(|e| format!("{}: {e}", full.display()))
                            .and_then(|raw| {
                                xmres_core::openapi::import_openapi(&raw, "explorer")
                                    .map_err(|e| e.to_string())
                            }) {
                            Ok(col) => {
                                *endpoints = col.requests;
                                *selected = 0;
                                *error = None;
                                *editing_path = false;
                            }
                            Err(e) => {
                                *error = Some(e);
                            }
                        }
                    }
                    _ => apply_text_key(key, spec_path, false),
                }
            } else if *filtering {
                match key.code {
                    KeyCode::Esc => {
                        *filtering = false;
                        filter.clear();
                        *selected = 0;
                    }
                    KeyCode::Enter => *filtering = false,
                    _ => {
                        apply_text_key(key, filter, false);
                        *selected = 0;
                    }
                }
            } else {
                let q = filter.as_str().trim().to_ascii_lowercase();
                let filtered: Vec<usize> = endpoints
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| {
                        q.is_empty()
                            || r.name.to_ascii_lowercase().contains(&q)
                            || r.url.to_ascii_lowercase().contains(&q)
                            || r.method.as_str().to_ascii_lowercase().contains(&q)
                    })
                    .map(|(i, _)| i)
                    .collect();

                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => state.modal = ModalState::None,
                    KeyCode::Char('p') => *editing_path = true,
                    KeyCode::Char('/') => *filtering = true,
                    KeyCode::Down | KeyCode::Char('j') => {
                        if *selected + 1 < filtered.len() {
                            *selected += 1;
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        *selected = selected.saturating_sub(1);
                    }
                    KeyCode::Enter => {
                        if let Some(&real_idx) = filtered.get(*selected)
                            && let Some(req) = endpoints.get(real_idx).cloned()
                        {
                            let name = req.name.clone();
                            let tab = state.tab_mut();
                            tab.current_request = req.clone();
                            tab.saved_snapshot = req;
                            tab.sync_forms_from_request();
                            tab.last_result = None;
                            tab.invalidate_response_cache();
                            state.modal = ModalState::None;
                            state.focus = crate::state::FocusPane::Request;
                            state.set_status(format!("Loaded OpenAPI endpoint `{name}`"));
                        }
                    }
                    _ => {}
                }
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
                    let removed_name = {
                        let tab = state.tab_mut();
                        if let Some(col) = tab.collections.get_mut(c_idx)
                            && r_idx < col.requests.len()
                        {
                            let removed = col.requests.remove(r_idx);
                            runtime.service.store().save_collection(col)?;
                            tab.selected_tree_idx = tab.selected_tree_idx.saturating_sub(1);
                            Some(removed.name)
                        } else {
                            None
                        }
                    };
                    if let Some(name) = removed_name {
                        state.set_status(format!("Deleted `{name}`"));
                    }
                    state.modal = ModalState::None;
                }
                KeyCode::Char('n') | KeyCode::Esc => {
                    state.modal = ModalState::None;
                }
                _ => {}
            }
        }
        ModalState::ConfirmUnsaved { .. } => {
            let ModalState::ConfirmUnsaved { action, .. } =
                std::mem::replace(&mut state.modal, ModalState::None)
            else {
                return Ok(());
            };
            match key.code {
                KeyCode::Char('s') | KeyCode::Enter => {
                    if save_active_request(state, runtime)? {
                        perform_pending_action(action, state, runtime);
                    }
                }
                KeyCode::Char('d') => {
                    state.tab_mut().mark_saved();
                    perform_pending_action(action, state, runtime);
                }
                KeyCode::Esc | KeyCode::Char('c') => {}
                _ => {
                    let req_name = state.tab().current_request.name.clone();
                    state.modal = ModalState::ConfirmUnsaved {
                        action,
                        request_name: req_name,
                    };
                }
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
                    if !new_name.is_empty() {
                        let tab = state.tab_mut();
                        if let Some(col) = tab.collections.get_mut(c_idx)
                            && let Some(req) = col.requests.get_mut(r_idx)
                        {
                            req.name = new_name.clone();
                            let req_id = req.id.clone();
                            runtime.service.store().save_collection(col)?;
                            if tab.current_request.id == req_id {
                                tab.current_request.name = new_name.clone();
                                tab.saved_snapshot.name = new_name.clone();
                            }
                            state.set_status(format!("Renamed to `{new_name}`"));
                        }
                    }
                    state.modal = ModalState::None;
                }
                _ => apply_text_key(key, name, false),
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
                let col_id_raw = collection.as_str().trim().to_string();
                if !req_name.is_empty() {
                    let col_id = if col_id_raw.is_empty() {
                        "default".to_string()
                    } else {
                        col_id_raw
                    };
                    let req = RequestSpec {
                        id: make_slug(&req_name),
                        name: req_name,
                        url: "{{base_url}}/".to_string(),
                        ..Default::default()
                    };
                    let c_idx = {
                        let tab = state.tab_mut();
                        let idx = if let Some(idx) =
                            tab.collections.iter().position(|c| c.id == col_id)
                        {
                            tab.collections[idx].requests.push(req.clone());
                            idx
                        } else {
                            tab.collections.push(Collection {
                                id: col_id.clone(),
                                name: col_id,
                                description: None,
                                requests: vec![req.clone()],
                            });
                            tab.collections.len() - 1
                        };
                        if let Err(e) = runtime.service.store().save_collection(&tab.collections[idx])
                        {
                            state.set_error_status(format!("Failed saving collection: {e}"));
                            state.modal = ModalState::None;
                            return Ok(());
                        }
                        idx
                    };
                    let req_name = req.name.clone();
                    let tab = state.tab_mut();
                    tab.current_collection_idx = Some(c_idx);
                    tab.current_request = req.clone();
                    tab.saved_snapshot = req;
                    tab.sync_forms_from_request();
                    state.set_status(format!("Created `{req_name}`"));
                }
                state.modal = ModalState::None;
            }
            _ => {
                let target = if *active_field == 0 { name } else { collection };
                apply_text_key(key, target, false);
            }
        },
        ModalState::History { .. } => {
            handle_history_modal_key(key, terminal, state, client, runtime, tx)?;
        }
        ModalState::ProjectPicker { .. } => {
            handle_project_picker_key(key, state, runtime)?;
        }
    }
    Ok(())
}

fn handle_history_modal_key(
    key: KeyEvent,
    terminal: Option<&mut Terminal<CrosstermBackend<io::Stdout>>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> Result<()> {
    let ModalState::History {
        mut entries,
        mut selected,
        mut search,
        mut searching,
        mut detail_scroll,
    } = std::mem::replace(&mut state.modal, ModalState::None)
    else {
        return Ok(());
    };

    if searching {
        match key.code {
            KeyCode::Esc => {
                searching = false;
                search.clear();
                entries = query_history(runtime, "");
                selected = 0;
                detail_scroll = 0;
            }
            KeyCode::Enter => {
                searching = false;
            }
            _ => {
                apply_text_key(key, &mut search, false);
                entries = query_history(runtime, search.as_str());
                selected = 0;
                detail_scroll = 0;
            }
        }
        state.modal = ModalState::History {
            entries,
            selected,
            search,
            searching,
            detail_scroll,
        };
        return Ok(());
    }

    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => return Ok(()),
        KeyCode::Char('/') => {
            searching = true;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if selected + 1 < entries.len() {
                selected += 1;
                detail_scroll = 0;
            }
        }
        KeyCode::Up | KeyCode::Char('k') => {
            selected = selected.saturating_sub(1);
            detail_scroll = 0;
        }
        KeyCode::PageDown => {
            detail_scroll = detail_scroll.saturating_add(8);
        }
        KeyCode::PageUp => {
            detail_scroll = detail_scroll.saturating_sub(8);
        }
        KeyCode::Char('l') => {
            if let Some(entry) = entries.get(selected) {
                load_history_entry_into_editor(entry, state);
                return Ok(());
            }
        }
        KeyCode::Char('m') => {
            if let Some(entry) = entries.get(selected) {
                let is_same = state
                    .pinned_history
                    .as_ref()
                    .is_some_and(|p| p.id == entry.id);
                if is_same {
                    state.pinned_history = None;
                    state.set_status("Unpinned history entry A");
                } else {
                    let short_id = &entry.id[..8.min(entry.id.len())];
                    state.pinned_history = Some(entry.clone());
                    state.set_status(format!(
                        "Pinned {short_id} as A (select B & press 'c' to compare)"
                    ));
                }
            }
        }
        KeyCode::Char('c') => {
            if let Some(entry) = entries.get(selected) {
                if let Some(pinned) = state.pinned_history.as_ref() {
                    let report = xmres_core::diff::compare_responses(
                        pinned.status,
                        pinned.duration_ms,
                        pinned.size_bytes,
                        &pinned.headers,
                        pinned.body_preview.as_bytes(),
                        entry.status,
                        entry.duration_ms,
                        entry.size_bytes,
                        &entry.headers,
                        entry.body_preview.as_bytes(),
                    );
                    let id_a = &pinned.id[..8.min(pinned.id.len())];
                    let id_b = &entry.id[..8.min(entry.id.len())];
                    state.modal = ModalState::ResponseCompare {
                        title: format!("History {id_a} vs History {id_b}"),
                        report,
                        scroll: 0,
                    };
                    return Ok(());
                } else if let Some(cur) = state.tab().last_result.as_ref().and_then(|r| r.response.as_ref()) {
                    let report = xmres_core::diff::compare_responses(
                        entry.status,
                        entry.duration_ms,
                        entry.size_bytes,
                        &entry.headers,
                        entry.body_preview.as_bytes(),
                        Some(cur.status),
                        cur.duration_ms,
                        cur.size_bytes,
                        &cur.headers,
                        &cur.body,
                    );
                    let short_id = &entry.id[..8.min(entry.id.len())];
                    state.modal = ModalState::ResponseCompare {
                        title: format!("History {short_id} vs Current Response"),
                        report,
                        scroll: 0,
                    };
                    return Ok(());
                } else {
                    state.set_status("Pin A with 'm' or send a request first to compare");
                }
            }
        }
        KeyCode::Enter => {
            if let Some(entry) = entries.get(selected) {
                load_history_entry_into_editor(entry, state);
                execute_action(
                    PaletteAction::SendRequest,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                )?;
                return Ok(());
            }
        }
        _ => {}
    }

    state.modal = ModalState::History {
        entries,
        selected,
        search,
        searching,
        detail_scroll,
    };
    Ok(())
}

fn query_history(runtime: &RuntimeCtx, query: &str) -> Vec<xmres_storage::history::HistoryEntry> {
    let db_path = runtime.service.store().history_db_path();
    let Ok(store) = HistoryStore::open(&db_path) else {
        return Vec::new();
    };
    let q = query.trim();
    if q.is_empty() {
        store.list_recent(100).unwrap_or_default()
    } else {
        store.search(q, 100).unwrap_or_default()
    }
}

fn handle_project_picker_key(
    key: KeyEvent,
    state: &mut AppState,
    runtime: &mut RuntimeCtx,
) -> Result<()> {
    let ModalState::ProjectPicker {
        cwd,
        mut browse_dir,
        mut dir_entries,
        mut dir_selected,
        mut path_input,
        recent,
        mut recent_selected,
        mut view,
        mut editing,
        mut error,
        allow_dismiss,
    } = std::mem::replace(&mut state.modal, ModalState::None)
    else {
        return Ok(());
    };

    if editing {
        match key.code {
            KeyCode::Esc => editing = false,
            KeyCode::Tab => autocomplete_path(&mut path_input),
            KeyCode::Char(' ') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                autocomplete_path(&mut path_input);
            }
            KeyCode::Enter => {
                editing = false;
                let chosen = PathBuf::from(path_input.as_str().trim());
                if let Some(msg) = try_open_project(&chosen, runtime)? {
                    error = Some(msg);
                } else {
                    finish_open_project(state, runtime)?;
                    return Ok(());
                }
            }
            _ => apply_text_key(key, &mut path_input, false),
        }
        state.modal = ModalState::ProjectPicker {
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
        };
        return Ok(());
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('n') {
        let target = if view == PickerView::Browse {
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
        }
        return Ok(());
    }

    if key.code == KeyCode::Esc {
        state.pending_save_request = None;
        if !allow_dismiss {
            state.enter_scratchpad();
        }
        return Ok(());
    }

    if key.code == KeyCode::Char('x') {
        state.pending_save_request = None;
        state.enter_scratchpad();
        return Ok(());
    }

    let mut handled_nav = true;
    match key.code {
        KeyCode::Char('q') => {
            state.should_quit = true;
            return Ok(());
        }
        KeyCode::Char('1') => view = PickerView::PathInput,
        KeyCode::Char('2') => view = PickerView::Recent,
        KeyCode::Char('3') => view = PickerView::Browse,
        KeyCode::Tab => {
            view = match view {
                PickerView::PathInput => PickerView::Recent,
                PickerView::Recent => PickerView::Browse,
                PickerView::Browse => PickerView::PathInput,
            };
        }
        KeyCode::BackTab => {
            view = match view {
                PickerView::PathInput => PickerView::Browse,
                PickerView::Recent => PickerView::PathInput,
                PickerView::Browse => PickerView::Recent,
            };
        }
        _ => handled_nav = false,
    }

    if !handled_nav {
        match view {
            PickerView::PathInput => match key.code {
                KeyCode::Char('i') => editing = true,
                KeyCode::Enter => {
                    let chosen = PathBuf::from(path_input.as_str().trim());
                    if let Some(msg) = try_open_project(&chosen, runtime)? {
                        error = Some(msg);
                    } else {
                        finish_open_project(state, runtime)?;
                        return Ok(());
                    }
                }
                _ => {}
            },
            PickerView::Recent => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    recent_selected = recent_selected.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if recent_selected + 1 < recent.len() {
                        recent_selected += 1;
                    }
                }
                KeyCode::Enter if !recent.is_empty() => {
                    let chosen = recent[recent_selected].path.clone();
                    if let Some(msg) = try_open_project(&chosen, runtime)? {
                        error = Some(msg);
                    } else {
                        finish_open_project(state, runtime)?;
                        return Ok(());
                    }
                }
                _ => {}
            },
            PickerView::Browse => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    dir_selected = dir_selected.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if dir_selected + 1 < dir_entries.len() {
                        dir_selected += 1;
                    }
                }
                KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => {
                    if let Some(parent) = browse_dir.parent() {
                        browse_dir = parent.to_path_buf();
                        dir_entries = load_dir_entries(&browse_dir);
                        dir_selected = 0;
                        path_input.set_text(browse_dir.display().to_string());
                        error = None;
                    }
                }
                KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                    if let Some(item) = dir_entries.get(dir_selected).cloned() {
                        if item.is_xmres_project && key.code == KeyCode::Enter {
                            if let Some(msg) = try_open_project(&item.path, runtime)? {
                                error = Some(msg);
                            } else {
                                // Always calls `finish_open_project` so `pending_save_request` is preserved!
                                finish_open_project(state, runtime)?;
                                return Ok(());
                            }
                        } else {
                            browse_dir = item.path;
                            dir_entries = load_dir_entries(&browse_dir);
                            dir_selected = 0;
                            path_input.set_text(browse_dir.display().to_string());
                            error = None;
                        }
                    }
                }
                _ => {}
            },
        }
    }

    state.modal = ModalState::ProjectPicker {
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
    };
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

fn reload_environments_preserving(
    state: &mut AppState,
    runtime: &RuntimeCtx,
    prefer_active: Option<&str>,
    prefer_selected: Option<&str>,
) -> usize {
    let tab = state.tab_mut();
    if let Ok(envs) = runtime.service.store().list_environments() {
        tab.environments = envs;
    }
    if let Ok(proj) = runtime.service.store().load_project() {
        tab.project = proj;
    }
    if tab.environments.is_empty() {
        tab.active_env_idx = 0;
        return 0;
    }
    if let Some(name) = prefer_active
        && let Some(idx) = tab.environments.iter().position(|e| e.name == name)
    {
        tab.active_env_idx = idx;
    } else {
        tab.active_env_idx = tab.active_env_idx.min(tab.environments.len() - 1);
    }
    if let Some(name) = prefer_selected
        && let Some(idx) = tab.environments.iter().position(|e| e.name == name)
    {
        return idx;
    }
    tab.active_env_idx.min(tab.environments.len() - 1)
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

    let env_count = state.tab().environments.len();
    if env_count > 0 {
        env_selected = env_selected.min(env_count - 1);
    } else {
        env_selected = 0;
    }

    match &mut sub_modal {
        EnvManagerSubModal::None => {
            error = None;
            let entry_count = state
                .tab()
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
                        if env_selected + 1 < env_count {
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
                            if let Some(env_name) = state
                                .tab()
                                .environments
                                .get(env_selected)
                                .map(|e| e.name.clone())
                            {
                                state.tab_mut().active_env_idx = env_selected;
                                state.set_status(format!("Environment: {env_name}"));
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
                            if let Some(env) = state.tab().environments.get(env_selected) {
                                sub_modal = EnvManagerSubModal::RenameEnv {
                                    old_name: env.name.clone(),
                                    name: TextBuffer::from_text(&env.name),
                                };
                            }
                        }
                        KeyCode::Char('d') => {
                            if env_count <= 1 {
                                error = Some(
                                    "Cannot delete the last remaining environment".to_string(),
                                );
                            } else if let Some(env) = state.tab().environments.get(env_selected) {
                                sub_modal = EnvManagerSubModal::ConfirmDeleteEnv {
                                    name: env.name.clone(),
                                };
                            }
                        }
                        KeyCode::Char('D') | KeyCode::Char('*') => {
                            if let Some(name) = state
                                .tab()
                                .environments
                                .get(env_selected)
                                .map(|e| e.name.clone())
                            {
                                match runtime.service.store().set_default_environment(&name) {
                                    Ok(cfg) => {
                                        state.tab_mut().project = cfg;
                                        state.set_status(format!(
                                            "Default environment set to `{name}`"
                                        ));
                                    }
                                    Err(e) => error = Some(e.to_string()),
                                }
                            }
                        }
                        _ => {}
                    },
                    EnvManagerFocus::Entries => match key.code {
                        KeyCode::Char('a') => {
                            if env_count > 0 {
                                sub_modal = EnvManagerSubModal::EditVar {
                                    original_key: None,
                                    key: TextBuffer::from_text(""),
                                    value: TextBuffer::from_text(""),
                                    active_field: 0,
                                };
                            }
                        }
                        KeyCode::Char('s') => {
                            if env_count > 0 {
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
                            if let Some(env) = state.tab().environments.get(env_selected) {
                                let entries = sorted_env_entries(env);
                                if let Some((is_secret, k, _)) = entries.get(entry_selected) {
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
                            if let Some(env) = state.tab().environments.get(env_selected) {
                                let entries = sorted_env_entries(env);
                                if let Some((is_secret, k, _)) = entries.get(entry_selected) {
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
            KeyCode::Esc => {
                error = None;
                sub_modal = EnvManagerSubModal::None;
            }
            KeyCode::Enter => {
                let new_name = name.as_str().trim().to_string();
                if new_name.is_empty() {
                    error = Some("Environment name cannot be empty".into());
                } else if state.tab().environments.iter().any(|e| e.name == new_name) {
                    error = Some(format!("Environment `{new_name}` already exists"));
                } else {
                    let active_name = state.tab().active_environment().map(|e| e.name.clone());
                    let new_env = Environment {
                        name: new_name.clone(),
                        ..Default::default()
                    };
                    match runtime.service.store().save_environment(&new_env) {
                        Ok(()) => {
                            env_selected = reload_environments_preserving(
                                state,
                                runtime,
                                active_name.as_deref(),
                                Some(&new_name),
                            );
                            entry_selected = 0;
                            error = None;
                            sub_modal = EnvManagerSubModal::None;
                            state.set_status(format!("Created environment `{new_name}`"));
                        }
                        Err(e) => error = Some(e.to_string()),
                    }
                }
            }
            _ => apply_text_key(key, name, false),
        },
        EnvManagerSubModal::RenameEnv { old_name, name } => match key.code {
            KeyCode::Esc => {
                error = None;
                sub_modal = EnvManagerSubModal::None;
            }
            KeyCode::Enter => {
                let new_name = name.as_str().trim().to_string();
                let active_name = state.tab().active_environment().map(|e| e.name.clone());
                let old = old_name.clone();
                match runtime.service.rename_environment(&old, &new_name) {
                    Ok(renamed) => {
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
                        error = None;
                        sub_modal = EnvManagerSubModal::None;
                        state.set_status(format!("Renamed `{old}` -> `{}`", renamed.name));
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
                let active_name = state.tab().active_environment().map(|e| e.name.clone());
                match runtime.service.delete_environment(&target) {
                    Ok(()) => {
                        let prefer_active = active_name
                            .as_deref()
                            .filter(|n| *n != target.as_str());
                        env_selected =
                            reload_environments_preserving(state, runtime, prefer_active, None);
                        entry_selected = 0;
                        error = None;
                        sub_modal = EnvManagerSubModal::None;
                        state.set_status(format!("Deleted environment `{target}`"));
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
            KeyCode::Esc => {
                error = None;
                sub_modal = EnvManagerSubModal::None;
            }
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                *active_field = (*active_field + 1) % 2;
            }
            KeyCode::Enter => {
                let new_key = key_buf.as_str().trim().to_string();
                let new_val = val_buf.as_str().to_string();
                if new_key.is_empty() {
                    error = Some("Variable key cannot be empty".into());
                } else if let Some(env) = state.tab_mut().environments.get_mut(env_selected) {
                    if let Some(orig) = original_key.as_ref()
                        && orig != &new_key
                    {
                        env.variables.remove(orig);
                    }
                    env.variables.insert(new_key.clone(), new_val);
                    match runtime.service.store().save_environment(env) {
                        Ok(()) => {
                            error = None;
                            sub_modal = EnvManagerSubModal::None;
                            state.set_status(format!("Saved variable `{new_key}`"));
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
            KeyCode::Esc => {
                error = None;
                sub_modal = EnvManagerSubModal::None;
            }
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
                } else if let Some(env) = state.tab_mut().environments.get_mut(env_selected) {
                    if let Some(orig) = original_key.as_ref()
                        && orig != &new_key
                    {
                        env.secrets.remove(orig);
                        let _ = runtime.service.secrets().remove_local(&env.name, orig);
                    }
                    env.secrets.insert(
                        new_key.clone(),
                        SecretRef {
                            source: *source,
                            key: None,
                        },
                    );
                    let mut save_err = runtime
                        .service
                        .store()
                        .save_environment(env)
                        .err()
                        .map(|e| e.to_string());
                    if save_err.is_none() && !new_val.is_empty() {
                        let res = match *source {
                            SecretSource::Keyring => {
                                runtime
                                    .service
                                    .secrets()
                                    .set_keyring(&env.name, &new_key, &new_val)
                            }
                            SecretSource::Auto | SecretSource::File => {
                                runtime
                                    .service
                                    .secrets()
                                    .set_local(&env.name, &new_key, &new_val)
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
                        error = None;
                        sub_modal = EnvManagerSubModal::None;
                        state.set_status(format!("Saved secret `{new_key}`"));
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
                if let Some(env) = state.tab_mut().environments.get_mut(env_selected) {
                    if was_secret {
                        env.secrets.remove(&target_key);
                        let _ = runtime.service.secrets().remove_local(&env.name, &target_key);
                    } else {
                        env.variables.remove(&target_key);
                    }
                    match runtime.service.store().save_environment(env) {
                        Ok(()) => {
                            entry_selected = entry_selected.saturating_sub(1);
                            error = None;
                            sub_modal = EnvManagerSubModal::None;
                            state.set_status(format!("Removed `{target_key}`"));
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
