pub mod actions;
pub mod modals;
pub mod mouse;

use std::io;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;
use xmres_core::{ApiKeyLocation, KeyValue};
use xmres_http_client::HttpClient;

use crate::events::actions::{
    AsyncEvent, RuntimeCtx, execute_action, jump_to_response_match, perform_pending_action,
    request_load_or_confirm_unsaved,
};
use crate::events::modals::handle_modal_key;
use crate::state::{
    AppState, AuthKind, BodyKind, CollectionTreeRow, EnvManagerSubModal, FocusPane, InputMode,
    ModalState, PaletteAction, PendingAction, RequestField, RequestTab,
};
use crate::text_edit::TextBuffer;
use crate::views::response::ensure_response_cache;

/// Handles terminal bracketed paste safely (never fires Normal-mode commands!).
pub fn handle_paste(text: &str, state: &mut AppState) {
    match &mut state.modal {
        ModalState::None => {}
        ModalState::NewRequest {
            name,
            collection,
            active_field,
        } => {
            let buf = if *active_field == 0 { name } else { collection };
            buf.insert_str(text, false);
            return;
        }
        ModalState::RenameRequest { name, .. } => {
            name.insert_str(text, false);
            return;
        }
        ModalState::ProjectPicker {
            path_input,
            editing: true,
            ..
        } => {
            path_input.insert_str(text, false);
            return;
        }
        ModalState::History {
            search,
            searching: true,
            ..
        } => {
            search.insert_str(text, false);
            return;
        }
        ModalState::ApiDiff {
            old_path,
            new_path,
            active_field,
            editing: true,
            ..
        } => {
            let target = if *active_field == 0 { old_path } else { new_path };
            target.insert_str(text, false);
            return;
        }
        ModalState::OpenApiExplorer {
            spec_path,
            editing_path: true,
            ..
        } => {
            spec_path.insert_str(text, false);
            return;
        }
        ModalState::OpenApiExplorer {
            filter,
            filtering: true,
            ..
        } => {
            filter.insert_str(text, false);
            return;
        }
        ModalState::EnvManager { sub_modal, .. } => {
            match sub_modal {
                EnvManagerSubModal::CreateEnv { name }
                | EnvManagerSubModal::RenameEnv { name, .. } => name.insert_str(text, false),
                EnvManagerSubModal::EditVar {
                    key,
                    value,
                    active_field,
                    ..
                } => {
                    if *active_field == 0 {
                        key.insert_str(text, false);
                    } else {
                        value.insert_str(text, false);
                    }
                }
                EnvManagerSubModal::EditSecret {
                    key,
                    value,
                    active_field,
                    ..
                } => {
                    if *active_field == 0 {
                        key.insert_str(text, false);
                    } else if *active_field == 1 {
                        value.insert_str(text, false);
                    }
                }
                _ => {}
            }
            return;
        }
        _ => return,
    }

    if state.mode == InputMode::CommandPalette {
        state
            .palette_query
            .push_str(&text.replace(['\r', '\n'], " "));
        state.palette_selected = 0;
        return;
    }

    if state.tab().response_search_active {
        let tab = state.tab_mut();
        tab.response_search_buf.insert_str(text, false);
        tab.response_search_query = tab.response_search_buf.as_str().to_string();
        tab.response_search_match_idx = 0;
        jump_to_response_match(state);
        return;
    }

    if state.tab().collection_filter_active {
        state.tab_mut().collection_filter.insert_str(text, false);
        state.tab_mut().selected_tree_idx = 0;
        return;
    }

    if state.mode != InputMode::Insert {
        return;
    }

    let is_multiline = state.tab().active_field == RequestField::TabContent
        && state.tab().request_tab == RequestTab::Body;

    if let Some(buf) = state.active_insert_buffer_mut() {
        buf.insert_str(text, is_multiline);
    }
    if state.tab().active_field == RequestField::Url
        || matches!(state.tab().request_tab, RequestTab::Body | RequestTab::Auth)
    {
        state.tab_mut().apply_forms_to_request();
    }
}

pub fn handle_key(
    key: KeyEvent,
    terminal: Option<&mut Terminal<CrosstermBackend<io::Stdout>>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> Result<()> {
    // Ignore KeyRelease / Repeat duplicates on enhanced-keyboard terminals.
    if key.kind != KeyEventKind::Press {
        return Ok(());
    }

    if !matches!(state.modal, ModalState::None) {
        return handle_modal_key(key, terminal, state, client, runtime, tx);
    }

    // Ctrl+1..9 tab switching (commits active edit cell first so nothing is lost!)
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && let KeyCode::Char(c) = key.code
        && let Some(digit) = c.to_digit(10)
        && (1..=9).contains(&digit)
    {
        if state.mode == InputMode::Insert {
            commit_insert_cell(state);
            state.mode = InputMode::Normal;
        }
        let idx = (digit - 1) as usize;
        if idx < state.tabs.len() {
            state.switch_project_tab(idx);
            let root = state.tab().root.clone();
            runtime.sync_to_root(&root);
        }
        return Ok(());
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
        if state.mode == InputMode::Insert {
            commit_insert_cell(state);
        }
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
        );
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('f') {
        return execute_action(
            PaletteAction::FormatJsonBody,
            terminal,
            state,
            client,
            runtime,
            tx,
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
                    execute_action(action, terminal, state, client, runtime, tx)?;
                }
            }
            _ => {}
        },
        InputMode::Insert => handle_insert_key(key, state),
        InputMode::Normal => {
            handle_normal_key(key, terminal, state, client, runtime, tx)?;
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
            KeyCode::Tab | KeyCode::Enter if state.accept_var_autocomplete() => {
                let is_cell = state.tab().active_field == RequestField::TabContent
                    && matches!(
                        state.tab().request_tab,
                        RequestTab::Headers | RequestTab::Query | RequestTab::Tests
                    );
                if is_cell {
                    commit_insert_cell(state);
                } else {
                    state.tab_mut().apply_forms_to_request();
                }
                return;
            }
            _ => {}
        }
    }

    if matches!(
        key.code,
        KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
    ) {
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

    if state.tab().active_field == RequestField::Url {
        if key.code == KeyCode::Enter {
            state.tab_mut().apply_forms_to_request();
            state.mode = InputMode::Normal;
            return;
        }
        apply_text_key(key, &mut state.tab_mut().url_buf, false);
        state.tab_mut().apply_forms_to_request();
        return;
    }

    match state.tab().request_tab {
        RequestTab::Body => {
            if key.code == KeyCode::Tab {
                state.tab_mut().body_buf.insert_str("  ", true);
            } else {
                apply_text_key(key, &mut state.tab_mut().body_buf, true);
            }
            state.tab_mut().apply_forms_to_request();
        }
        RequestTab::Headers | RequestTab::Query => {
            if key.code == KeyCode::Enter {
                commit_insert_cell(state);
                state.mode = InputMode::Normal;
            } else if key.code == KeyCode::Tab {
                commit_insert_cell(state);
                let next_col = usize::from(state.tab().kv_state.selected_col == 0);
                state.tab_mut().kv_state.selected_col = next_col;
                load_kv_cell_into_buf(state);
            } else {
                apply_text_key(key, &mut state.tab_mut().kv_state.edit_buf, false);
            }
        }
        RequestTab::Auth => {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('r') {
                let reveal = &mut state.tab_mut().auth_reveal_secret;
                *reveal = !*reveal;
                return;
            }
            if key.code == KeyCode::Enter {
                state.tab_mut().apply_forms_to_request();
                state.mode = InputMode::Normal;
            } else if let Some(buf) = state.tab_mut().auth_form.active_buffer_mut() {
                apply_text_key(key, buf, false);
                state.tab_mut().apply_forms_to_request();
            }
        }
        RequestTab::Tests => {
            if key.code == KeyCode::Enter {
                commit_insert_cell(state);
                state.mode = InputMode::Normal;
            } else {
                apply_text_key(key, &mut state.tab_mut().tests_edit_buf, false);
            }
        }
    }
}

pub fn apply_text_key(key: KeyEvent, buf: &mut TextBuffer, multiline: bool) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    if ctrl {
        match key.code {
            KeyCode::Char('z') => {
                buf.undo();
                return;
            }
            KeyCode::Char('y') => {
                buf.redo();
                return;
            }
            KeyCode::Char('w') => {
                buf.delete_word_back();
                return;
            }
            KeyCode::Char('u') => {
                buf.kill_to_line_start();
                return;
            }
            KeyCode::Char('k') => {
                buf.kill_to_line_end();
                return;
            }
            KeyCode::Char('a') => {
                buf.move_home();
                return;
            }
            KeyCode::Char('e') => {
                buf.move_end();
                return;
            }
            KeyCode::Left => {
                buf.move_word_left();
                return;
            }
            KeyCode::Right => {
                buf.move_word_right();
                return;
            }
            _ => return,
        }
    }

    if alt {
        match key.code {
            KeyCode::Left | KeyCode::Char('b') => {
                buf.move_word_left();
                return;
            }
            KeyCode::Right | KeyCode::Char('f') => {
                buf.move_word_right();
                return;
            }
            KeyCode::Backspace => {
                buf.delete_word_back();
                return;
            }
            _ => return,
        }
    }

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

pub fn load_kv_cell_into_buf(state: &mut AppState) {
    let tab = state.tab_mut();
    let row = tab.kv_state.selected_row;
    let col = tab.kv_state.selected_col;
    let text = tab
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
    tab.kv_state.edit_buf.set_text(text);
}

pub fn commit_insert_cell(state: &mut AppState) {
    if state.mode != InputMode::Insert || state.tab().active_field != RequestField::TabContent {
        state.tab_mut().apply_forms_to_request();
        return;
    }
    let req_tab = state.tab().request_tab;
    match req_tab {
        RequestTab::Headers | RequestTab::Query => {
            let tab = state.tab_mut();
            let row = tab.kv_state.selected_row;
            let col = tab.kv_state.selected_col;
            let val = tab.kv_state.edit_buf.as_str().to_string();
            if let Some(list) = tab.active_kv_list_mut()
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
            let tab = state.tab_mut();
            let idx = tab.tests_selected;
            let val = tab.tests_edit_buf.as_str().trim().to_string();
            if idx < tab.current_request.tests.len() {
                if val.is_empty() {
                    tab.current_request.tests.remove(idx);
                    tab.tests_selected = tab.tests_selected.saturating_sub(1);
                } else {
                    tab.current_request.tests[idx] = val;
                }
            }
        }
        _ => {}
    }
    state.tab_mut().apply_forms_to_request();
}

fn handle_normal_key(
    key: KeyEvent,
    terminal: Option<&mut Terminal<CrosstermBackend<io::Stdout>>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> Result<()> {
    // Active search in Response pane
    if state.tab().response_search_active {
        match key.code {
            KeyCode::Esc => {
                let tab = state.tab_mut();
                tab.response_search_active = false;
                tab.response_search_query.clear();
                tab.response_search_buf.clear();
                tab.response_search_match_idx = 0;
            }
            KeyCode::Enter => {
                let tab = state.tab_mut();
                tab.response_search_active = false;
                tab.response_search_query = tab.response_search_buf.as_str().to_string();
                jump_to_response_match(state);
            }
            _ => {
                let tab = state.tab_mut();
                apply_text_key(key, &mut tab.response_search_buf, false);
                tab.response_search_query = tab.response_search_buf.as_str().to_string();
                tab.response_search_match_idx = 0;
                jump_to_response_match(state);
            }
        }
        return Ok(());
    }

    // Active filter in Collections sidebar
    if state.tab().collection_filter_active {
        match key.code {
            KeyCode::Esc => {
                let tab = state.tab_mut();
                tab.collection_filter_active = false;
                tab.collection_filter.clear();
                tab.selected_tree_idx = 0;
            }
            KeyCode::Enter => {
                state.tab_mut().collection_filter_active = false;
            }
            _ => {
                let tab = state.tab_mut();
                apply_text_key(key, &mut tab.collection_filter, false);
                tab.selected_tree_idx = 0;
            }
        }
        return Ok(());
    }

    // Ctrl+W closes active project tab ONLY in Normal mode (never in Insert mode!).
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('w') {
        if state.tab().is_dirty() {
            let req_name = state.tab().current_request.name.clone();
            state.modal = ModalState::ConfirmUnsaved {
                action: PendingAction::CloseTab,
                request_name: req_name,
            };
        } else {
            perform_pending_action(PendingAction::CloseTab, state, runtime);
        }
        return Ok(());
    }

    if key.modifiers.contains(KeyModifiers::CONTROL)
        && key.code == KeyCode::Char('r')
        && state.focus == FocusPane::Request
        && state.tab().request_tab == RequestTab::Auth
    {
        let reveal = &mut state.tab_mut().auth_reveal_secret;
        *reveal = !*reveal;
        let msg = if *reveal {
            "Auth secrets revealed"
        } else {
            "Auth secrets masked"
        };
        state.set_status(msg);
        return Ok(());
    }

    match key.code {
        KeyCode::Char('q') => {
            execute_action(PaletteAction::Quit, terminal, state, client, runtime, tx)?;
        }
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
            execute_action(
                PaletteAction::ToggleSidebar,
                terminal,
                state,
                client,
                runtime,
                tx,
            )?;
        }
        KeyCode::Tab => match state.focus {
            FocusPane::Request => {
                let tab = state.tab_mut();
                tab.request_tab = tab.request_tab.next();
            }
            FocusPane::Response => {
                let tab = state.tab_mut();
                tab.response_tab = tab.response_tab.next();
            }
            FocusPane::Collections => {}
        },
        KeyCode::BackTab => match state.focus {
            FocusPane::Request => {
                let tab = state.tab_mut();
                tab.request_tab = tab.request_tab.prev();
            }
            FocusPane::Response => {
                let tab = state.tab_mut();
                tab.response_tab = tab.response_tab.prev();
            }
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
            )?;
        }
        KeyCode::Char('H') => {
            execute_action(
                PaletteAction::OpenHistory,
                terminal,
                state,
                client,
                runtime,
                tx,
            )?;
        }
        KeyCode::Char('T') => {
            execute_action(
                PaletteAction::CycleTheme,
                terminal,
                state,
                client,
                runtime,
                tx,
            )?;
        }
        KeyCode::Char('y') => {
            execute_action(
                PaletteAction::CopyResponseOrCurl,
                terminal,
                state,
                client,
                runtime,
                tx,
            )?;
        }
        KeyCode::Char('?') => state.modal = ModalState::Help { scroll: 0 },
        KeyCode::Char('r') => {
            execute_action(
                PaletteAction::SendRequest,
                terminal,
                state,
                client,
                runtime,
                tx,
            )?;
        }
        KeyCode::Esc => {
            if state.tab_mut().cancel_in_flight() {
                state.set_status("Cancelled request");
            } else if !state.tab().response_search_query.is_empty() {
                let tab = state.tab_mut();
                tab.response_search_query.clear();
                tab.response_search_buf.clear();
                tab.response_search_match_idx = 0;
            } else if !state.tab().collection_filter.as_str().is_empty() {
                let tab = state.tab_mut();
                tab.collection_filter.clear();
                tab.selected_tree_idx = 0;
            } else if state.zoomed_pane.is_some() {
                state.zoomed_pane = None;
            }
        }
        KeyCode::Char('m') => {
            let tab = state.tab_mut();
            tab.current_request.method = tab.current_request.method.next();
        }
        KeyCode::Char('E') => state.open_env_manager(),
        KeyCode::Char('w') if state.focus == FocusPane::Response => {
            let wrap = {
                let tab = state.tab_mut();
                tab.response_wrap = !tab.response_wrap;
                tab.response_hscroll = 0;
                tab.response_wrap
            };
            state.set_status(if wrap {
                "Response wrap: ON"
            } else {
                "Response wrap: OFF (Left/Right to scroll)"
            });
        }
        KeyCode::Enter | KeyCode::Char(' ')
            if state.focus == FocusPane::Response
                && state.tab().response_tab == crate::state::ResponseTab::Body =>
        {
            let theme = state.theme();
            ensure_response_cache(state.tab_mut(), &theme);
            let line_idx = state.tab().response_scroll as usize;
            let path_opt = state
                .tab()
                .response_cache
                .as_ref()
                .and_then(|c| c.line_paths.get(line_idx))
                .cloned();
            if let Some(path) = path_opt
                && path != "$"
            {
                let tab = state.tab_mut();
                let collapsed = if tab.response_collapsed_paths.contains(&path) {
                    tab.response_collapsed_paths.remove(&path);
                    false
                } else {
                    tab.response_collapsed_paths.insert(path.clone());
                    true
                };
                tab.invalidate_response_cache();
                state.set_status(if collapsed {
                    format!("Collapsed {path}")
                } else {
                    format!("Expanded {path}")
                });
            }
        }
        KeyCode::Char('Y')
            if state.focus == FocusPane::Response
                && state.tab().response_tab == crate::state::ResponseTab::Body =>
        {
            let theme = state.theme();
            ensure_response_cache(state.tab_mut(), &theme);
            let line_idx = state.tab().response_scroll as usize;
            let path_opt = state
                .tab()
                .response_cache
                .as_ref()
                .and_then(|c| c.line_paths.get(line_idx))
                .cloned();
            if let Some(path) = path_opt {
                match crate::clipboard::copy_to_clipboard(&path) {
                    Ok(_) => state.set_status(format!("Copied JSONPath: {path}")),
                    Err(e) => state.set_status(format!("JSONPath {path} (copy failed: {e})")),
                }
            }
        }
        KeyCode::Char('/') if state.focus == FocusPane::Response => {
            let tab = state.tab_mut();
            tab.response_search_active = true;
            let q = tab.response_search_query.clone();
            tab.response_search_buf.set_text(q);
        }
        KeyCode::Char('/') if state.focus == FocusPane::Collections => {
            state.tab_mut().collection_filter_active = true;
        }
        KeyCode::Char('n')
            if state.focus == FocusPane::Response
                && !state.tab().response_search_query.is_empty() =>
        {
            state.tab_mut().response_search_match_idx =
                state.tab().response_search_match_idx.saturating_add(1);
            jump_to_response_match(state);
        }
        KeyCode::Char('N')
            if state.focus == FocusPane::Response
                && !state.tab().response_search_query.is_empty() =>
        {
            let theme = state.theme();
            ensure_response_cache(state.tab_mut(), &theme);
            let total = state
                .tab()
                .response_cache
                .as_ref()
                .map(|c| c.match_lines.len())
                .unwrap_or(0);
            if total > 0 {
                let cur = state.tab().response_search_match_idx % total;
                state.tab_mut().response_search_match_idx = (cur + total - 1) % total;
                jump_to_response_match(state);
            }
        }
        KeyCode::PageDown if state.focus == FocusPane::Response => {
            let tab = state.tab_mut();
            tab.response_scroll = tab.response_scroll.saturating_add(15);
        }
        KeyCode::PageUp if state.focus == FocusPane::Response => {
            let tab = state.tab_mut();
            tab.response_scroll = tab.response_scroll.saturating_sub(15);
        }
        KeyCode::Char('d')
            if state.focus == FocusPane::Response
                && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            let tab = state.tab_mut();
            tab.response_scroll = tab.response_scroll.saturating_add(15);
        }
        KeyCode::Char('u')
            if state.focus == FocusPane::Response
                && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            let tab = state.tab_mut();
            tab.response_scroll = tab.response_scroll.saturating_sub(15);
        }
        KeyCode::Char('g') | KeyCode::Home if state.focus == FocusPane::Response => {
            let tab = state.tab_mut();
            tab.response_scroll = 0;
            tab.response_hscroll = 0;
        }
        KeyCode::Char('G') | KeyCode::End if state.focus == FocusPane::Response => {
            let theme = state.theme();
            ensure_response_cache(state.tab_mut(), &theme);
            let lines = state
                .tab()
                .response_cache
                .as_ref()
                .map(|c| c.styled_lines.len())
                .unwrap_or(0);
            state.tab_mut().response_scroll = lines.saturating_sub(5).min(u16::MAX as usize) as u16;
        }
        KeyCode::Left | KeyCode::Char('h')
            if state.focus == FocusPane::Response && !state.tab().response_wrap =>
        {
            let tab = state.tab_mut();
            tab.response_hscroll = tab.response_hscroll.saturating_sub(4);
        }
        KeyCode::Right | KeyCode::Char('l')
            if state.focus == FocusPane::Response && !state.tab().response_wrap =>
        {
            let tab = state.tab_mut();
            tab.response_hscroll = tab.response_hscroll.saturating_add(4);
        }
        KeyCode::Char('n') => {
            execute_action(
                PaletteAction::NewRequest,
                terminal,
                state,
                client,
                runtime,
                tx,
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
            )?;
        }
        KeyCode::Char('u') => {
            state.focus = FocusPane::Request;
            state.tab_mut().active_field = RequestField::Url;
            state.mode = InputMode::Insert;
        }
        KeyCode::Char('b') => {
            state.focus = FocusPane::Request;
            let tab = state.tab_mut();
            tab.request_tab = RequestTab::Body;
            tab.active_field = RequestField::TabContent;
            if tab.body_kind == BodyKind::None {
                tab.body_kind = BodyKind::Json;
            }
            state.mode = InputMode::Insert;
        }
        KeyCode::Char('i') => {
            state.focus = FocusPane::Request;
            enter_edit_on_active_field(state);
        }
        KeyCode::Char('[') => {
            state.prev_project_tab();
            let root = state.tab().root.clone();
            runtime.sync_to_root(&root);
        }
        KeyCode::Char(']') => {
            state.next_project_tab();
            let root = state.tab().root.clone();
            runtime.sync_to_root(&root);
        }
        KeyCode::Char('a') if state.focus == FocusPane::Request => match state.tab().request_tab {
            RequestTab::Headers | RequestTab::Query => {
                let tab = state.tab_mut();
                if let Some(list) = tab.active_kv_list_mut() {
                    list.push(KeyValue::new("", ""));
                    tab.kv_state.selected_row = list.len() - 1;
                    tab.kv_state.selected_col = 0;
                    tab.active_field = RequestField::TabContent;
                }
                load_kv_cell_into_buf(state);
                state.mode = InputMode::Insert;
            }
            RequestTab::Tests => {
                let tab = state.tab_mut();
                tab.current_request.tests.push(String::new());
                tab.tests_selected = tab.current_request.tests.len() - 1;
                tab.tests_edit_buf.set_text("");
                tab.active_field = RequestField::TabContent;
                state.mode = InputMode::Insert;
            }
            _ => {}
        },
        KeyCode::Char('x') if state.focus == FocusPane::Request => match state.tab().request_tab {
            RequestTab::Headers | RequestTab::Query => {
                let tab = state.tab_mut();
                let row = tab.kv_state.selected_row;
                if let Some(list) = tab.active_kv_list_mut()
                    && let Some(item) = list.get_mut(row)
                {
                    item.enabled = !item.enabled;
                }
            }
            RequestTab::Auth if state.tab().auth_form.kind == AuthKind::ApiKey => {
                let tab = state.tab_mut();
                tab.auth_form.api_location = match tab.auth_form.api_location {
                    ApiKeyLocation::Header => ApiKeyLocation::Query,
                    ApiKeyLocation::Query => ApiKeyLocation::Header,
                };
                tab.apply_forms_to_request();
            }
            RequestTab::Auth if state.tab().auth_form.kind == AuthKind::OAuth2 => {
                let tab = state.tab_mut();
                tab.auth_form.oauth_grant = match tab.auth_form.oauth_grant {
                    xmres_core::OAuth2GrantType::ClientCredentials => {
                        xmres_core::OAuth2GrantType::AuthorizationCode
                    }
                    xmres_core::OAuth2GrantType::AuthorizationCode => {
                        xmres_core::OAuth2GrantType::ClientCredentials
                    }
                };
                tab.apply_forms_to_request();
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
                )?;
            }
            FocusPane::Request => match state.tab().request_tab {
                RequestTab::Headers | RequestTab::Query => {
                    let tab = state.tab_mut();
                    let row = tab.kv_state.selected_row;
                    if let Some(list) = tab.active_kv_list_mut()
                        && row < list.len()
                    {
                        list.remove(row);
                        tab.kv_state.selected_row = tab.kv_state.selected_row.saturating_sub(1);
                    }
                }
                RequestTab::Tests => {
                    let tab = state.tab_mut();
                    let idx = tab.tests_selected;
                    if idx < tab.current_request.tests.len() {
                        tab.current_request.tests.remove(idx);
                        tab.tests_selected = tab.tests_selected.saturating_sub(1);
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
            state.set_status("Reset pane sizes (25% / 46%)");
        }
        KeyCode::Left | KeyCode::Char('h') if state.focus == FocusPane::Collections => {
            toggle_or_set_selected_group(state, Some(true));
        }
        KeyCode::Right | KeyCode::Char('l') if state.focus == FocusPane::Collections => {
            toggle_or_set_selected_group(state, Some(false));
        }
        KeyCode::Char(' ') if state.focus == FocusPane::Collections => {
            toggle_or_set_selected_group(state, None);
        }
        KeyCode::Left | KeyCode::Char('h') if state.focus == FocusPane::Request => {
            let tab = state.tab_mut();
            match tab.request_tab {
                RequestTab::Body => {
                    tab.body_kind = tab.body_kind.prev();
                    tab.apply_forms_to_request();
                }
                RequestTab::Headers | RequestTab::Query => tab.kv_state.selected_col = 0,
                RequestTab::Auth => {
                    tab.auth_form.kind = tab.auth_form.kind.prev();
                    tab.auth_form.field_idx = 0;
                    tab.apply_forms_to_request();
                }
                _ => {}
            }
        }
        KeyCode::Right | KeyCode::Char('l') if state.focus == FocusPane::Request => {
            let tab = state.tab_mut();
            match tab.request_tab {
                RequestTab::Body => {
                    tab.body_kind = tab.body_kind.next();
                    tab.apply_forms_to_request();
                }
                RequestTab::Headers | RequestTab::Query => tab.kv_state.selected_col = 1,
                RequestTab::Auth => {
                    tab.auth_form.kind = tab.auth_form.kind.next();
                    tab.auth_form.field_idx = 0;
                    tab.apply_forms_to_request();
                }
                _ => {}
            }
        }
        KeyCode::Char('j') | KeyCode::Down => match state.focus {
            FocusPane::Collections => {
                let len = state.tab().collection_tree_rows().len();
                let tab = state.tab_mut();
                if tab.selected_tree_idx + 1 < len {
                    tab.selected_tree_idx += 1;
                }
            }
            FocusPane::Response => {
                let tab = state.tab_mut();
                tab.response_scroll = tab.response_scroll.saturating_add(1);
            }
            FocusPane::Request => {
                let tab = state.tab_mut();
                match tab.request_tab {
                    RequestTab::Headers | RequestTab::Query => {
                        let len = tab.active_kv_list().len();
                        if tab.kv_state.selected_row + 1 < len {
                            tab.kv_state.selected_row += 1;
                        }
                    }
                    RequestTab::Auth => {
                        let max = tab.auth_form.field_count();
                        if tab.auth_form.field_idx + 1 < max {
                            tab.auth_form.field_idx += 1;
                        }
                    }
                    RequestTab::Tests => {
                        let len = tab.current_request.tests.len();
                        if tab.tests_selected + 1 < len {
                            tab.tests_selected += 1;
                        }
                    }
                    RequestTab::Body => {
                        if tab.active_field == RequestField::Url {
                            tab.active_field = RequestField::TabContent;
                        } else {
                            tab.body_scroll = tab.body_scroll.saturating_add(1);
                        }
                    }
                }
            }
        },
        KeyCode::Char('k') | KeyCode::Up => match state.focus {
            FocusPane::Collections => {
                let tab = state.tab_mut();
                tab.selected_tree_idx = tab.selected_tree_idx.saturating_sub(1);
            }
            FocusPane::Response => {
                let tab = state.tab_mut();
                tab.response_scroll = tab.response_scroll.saturating_sub(1);
            }
            FocusPane::Request => {
                let tab = state.tab_mut();
                match tab.request_tab {
                    RequestTab::Headers | RequestTab::Query => {
                        tab.kv_state.selected_row = tab.kv_state.selected_row.saturating_sub(1);
                    }
                    RequestTab::Auth => {
                        tab.auth_form.field_idx = tab.auth_form.field_idx.saturating_sub(1);
                    }
                    RequestTab::Tests => {
                        tab.tests_selected = tab.tests_selected.saturating_sub(1);
                    }
                    RequestTab::Body => {
                        if tab.body_scroll > 0 {
                            tab.body_scroll = tab.body_scroll.saturating_sub(1);
                        } else {
                            tab.active_field = RequestField::Url;
                        }
                    }
                }
            }
        },
        KeyCode::Enter => match state.focus {
            FocusPane::Collections => {
                let rows = state.tab().collection_tree_rows();
                if let Some(row) = rows.get(state.tab().selected_tree_idx).cloned() {
                    match row {
                        CollectionTreeRow::GroupHeader { id, .. } => {
                            let set = &mut state.tab_mut().collapsed_collections;
                            if !set.remove(&id) {
                                set.insert(id);
                            }
                        }
                        CollectionTreeRow::RequestItem {
                            collection_idx,
                            request_idx,
                            ..
                        } => {
                            request_load_or_confirm_unsaved(collection_idx, request_idx, state);
                        }
                    }
                }
            }
            FocusPane::Request => enter_edit_on_active_field(state),
            FocusPane::Response => {}
        },
        _ => {}
    }

    Ok(())
}

fn toggle_or_set_selected_group(state: &mut AppState, collapse: Option<bool>) {
    let rows = state.tab().collection_tree_rows();
    if let Some(CollectionTreeRow::GroupHeader { id, .. }) =
        rows.get(state.tab().selected_tree_idx).cloned()
    {
        let set = &mut state.tab_mut().collapsed_collections;
        match collapse {
            Some(true) => {
                set.insert(id);
            }
            Some(false) => {
                set.remove(&id);
            }
            None => {
                if !set.remove(&id) {
                    set.insert(id);
                }
            }
        }
    }
}

fn enter_edit_on_active_field(state: &mut AppState) {
    if state.tab().active_field == RequestField::Url {
        state.mode = InputMode::Insert;
        return;
    }
    match state.tab().request_tab {
        RequestTab::Body => {
            if state.tab().body_kind == BodyKind::None {
                state.tab_mut().body_kind = BodyKind::Json;
            }
            state.mode = InputMode::Insert;
        }
        RequestTab::Headers | RequestTab::Query => {
            if !state.tab().active_kv_list().is_empty() {
                load_kv_cell_into_buf(state);
                state.mode = InputMode::Insert;
            }
        }
        RequestTab::Auth => {
            if state.tab().auth_form.kind != AuthKind::None {
                state.mode = InputMode::Insert;
            }
        }
        RequestTab::Tests => {
            let idx = state.tab().tests_selected;
            if let Some(expr) = state.tab().current_request.tests.get(idx).cloned() {
                state.tab_mut().tests_edit_buf.set_text(expr);
                state.mode = InputMode::Insert;
            }
        }
    }
}
