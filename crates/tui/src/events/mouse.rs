use std::io;

use anyhow::Result;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use tokio::sync::mpsc;
use xmres_http_client::HttpClient;

use crate::events::actions::{
    AsyncEvent, RuntimeCtx, execute_action, finish_open_project, load_history_entry_into_editor,
    request_load_or_confirm_unsaved, try_open_project,
};
use crate::events::{commit_insert_cell, load_kv_cell_into_buf};
use crate::state::{
    AppState, AuthKind, CollectionTreeRow, EnvManagerFocus, EnvManagerSubModal, FocusPane,
    InputMode, ModalState, PaletteAction, PickerView, RequestField, RequestTab, ResizeDrag,
    load_dir_entries,
};

pub fn rect_contains(r: Rect, col: u16, row: u16) -> bool {
    r.width > 0
        && r.height > 0
        && col >= r.x
        && col < r.x.saturating_add(r.width)
        && row >= r.y
        && row < r.y.saturating_add(r.height)
}

pub fn handle_mouse(
    mouse: MouseEvent,
    terminal: Option<&mut Terminal<CrosstermBackend<io::Stdout>>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> Result<()> {
    let col = mouse.column;
    let row = mouse.row;

    if state.mode == InputMode::CommandPalette {
        return handle_palette_mouse(mouse, terminal, state, client, runtime, tx);
    }
    if !matches!(state.modal, ModalState::None) {
        return handle_modal_mouse(mouse, state, runtime);
    }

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
                let tab = state.tab_mut();
                tab.response_scroll = tab.response_scroll.saturating_sub(3);
            } else if rect_contains(state.layout.collections_pane, col, row) {
                let tab = state.tab_mut();
                tab.selected_tree_idx = tab.selected_tree_idx.saturating_sub(1);
            } else if rect_contains(state.layout.req_content, col, row) {
                let tab = state.tab_mut();
                match tab.request_tab {
                    RequestTab::Body => tab.body_scroll = tab.body_scroll.saturating_sub(2),
                    RequestTab::Headers | RequestTab::Query => {
                        tab.kv_state.selected_row = tab.kv_state.selected_row.saturating_sub(1);
                    }
                    RequestTab::Tests => {
                        tab.tests_selected = tab.tests_selected.saturating_sub(1);
                    }
                    RequestTab::Auth => {}
                }
            }
        }
        MouseEventKind::ScrollDown => {
            if rect_contains(state.layout.response_pane, col, row) {
                let tab = state.tab_mut();
                tab.response_scroll = tab.response_scroll.saturating_add(3);
            } else if rect_contains(state.layout.collections_pane, col, row) {
                let len = state.tab().collection_tree_rows().len();
                let tab = state.tab_mut();
                if tab.selected_tree_idx + 1 < len {
                    tab.selected_tree_idx += 1;
                }
            } else if rect_contains(state.layout.req_content, col, row) {
                let tab = state.tab_mut();
                match tab.request_tab {
                    RequestTab::Body => tab.body_scroll = tab.body_scroll.saturating_add(2),
                    RequestTab::Headers | RequestTab::Query => {
                        let len = tab.active_kv_list().len();
                        if tab.kv_state.selected_row + 1 < len {
                            tab.kv_state.selected_row += 1;
                        }
                    }
                    RequestTab::Tests => {
                        let len = tab.current_request.tests.len();
                        if tab.tests_selected + 1 < len {
                            tab.tests_selected += 1;
                        }
                    }
                    RequestTab::Auth => {}
                }
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            // Border drag handles
            if state.layout.collections_pane.width > 0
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

            // Top bar buttons & tabs
            if let Some((tab_idx, _)) = state
                .layout
                .project_tab_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                state.switch_project_tab(tab_idx);
                let root = state.tab().root.clone();
                runtime.sync_to_root(&root);
            } else if rect_contains(state.layout.new_tab_btn, col, row)
                || rect_contains(state.layout.open_btn, col, row)
            {
                execute_action(
                    PaletteAction::OpenProject,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                )?;
            } else if rect_contains(state.layout.history_btn, col, row) {
                execute_action(
                    PaletteAction::OpenHistory,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                )?;
            } else if rect_contains(state.layout.theme_btn, col, row) {
                execute_action(
                    PaletteAction::CycleTheme,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                )?;
            } else if rect_contains(state.layout.env_btn, col, row) {
                state.open_env_manager();
            } else if rect_contains(state.layout.help_btn, col, row) {
                state.modal = ModalState::Help { scroll: 0 };
            } else if rect_contains(state.layout.method_btn, col, row) {
                state.focus = FocusPane::Request;
                let tab = state.tab_mut();
                tab.current_request.method = tab.current_request.method.next();
            } else if rect_contains(state.layout.send_btn, col, row) {
                let action = if state.tab().is_loading {
                    PaletteAction::CancelRequest
                } else {
                    PaletteAction::SendRequest
                };
                execute_action(action, terminal, state, client, runtime, tx)?;
            } else if rect_contains(state.layout.url_box, col, row) {
                state.focus = FocusPane::Request;
                state.tab_mut().active_field = RequestField::Url;
                state.mode = InputMode::Insert;
            } else if let Some((tab, _)) = state
                .layout
                .req_tab_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                state.focus = FocusPane::Request;
                let active_tab = state.tab_mut();
                active_tab.request_tab = tab;
                active_tab.active_field = RequestField::TabContent;
            } else if rect_contains(state.layout.copy_btn, col, row) {
                execute_action(
                    PaletteAction::CopyResponseOrCurl,
                    terminal,
                    state,
                    client,
                    runtime,
                    tx,
                )?;
            } else if let Some((tab, _)) = state
                .layout
                .resp_tab_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                state.focus = FocusPane::Response;
                state.tab_mut().response_tab = tab;
            } else if rect_contains(state.layout.collection_list_area, col, row) {
                state.focus = FocusPane::Collections;
                let rel = row.saturating_sub(state.layout.collection_list_area.y) as usize;
                let idx = state.tab().collections_scroll_offset + rel;
                let rows = state.tab().collection_tree_rows();
                if let Some(tree_row) = rows.get(idx).cloned() {
                    state.tab_mut().selected_tree_idx = idx;
                    match tree_row {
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
            } else if rect_contains(state.layout.req_content, col, row) {
                handle_request_content_click(col, row, state);
            } else if rect_contains(state.layout.collections_pane, col, row) {
                state.focus = FocusPane::Collections;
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

fn handle_request_content_click(col: u16, row: u16, state: &mut AppState) {
    state.focus = FocusPane::Request;
    state.tab_mut().active_field = RequestField::TabContent;
    let req_tab = state.tab().request_tab;

    match req_tab {
        RequestTab::Body => {
            if let Some((kind, _)) = state
                .layout
                .body_type_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                let tab = state.tab_mut();
                tab.body_kind = kind;
                tab.apply_forms_to_request();
                return;
            }
            if rect_contains(state.layout.body_editor_area, col, row) {
                let tab = state.tab_mut();
                if tab.body_kind == crate::state::BodyKind::None {
                    tab.body_kind = crate::state::BodyKind::Json;
                }
                state.mode = InputMode::Insert;
            }
        }
        RequestTab::Headers | RequestTab::Query => {
            if row >= state.layout.kv_rows_top_y {
                let rel = (row - state.layout.kv_rows_top_y) as usize;
                let idx = state.tab().kv_state.scroll_offset + rel;
                let len = state.tab().active_kv_list().len();
                if idx < len {
                    let x_off = col.saturating_sub(state.layout.req_content.x);
                    if x_off < 6 {
                        if let Some(list) = state.tab_mut().active_kv_list_mut()
                            && let Some(item) = list.get_mut(idx)
                        {
                            item.enabled = !item.enabled;
                        }
                        state.tab_mut().kv_state.selected_row = idx;
                    } else {
                        let key_split = state.layout.req_content.x
                            + 6
                            + (state.layout.req_content.width.saturating_sub(6) * 38) / 100;
                        let target_col = usize::from(col >= key_split);
                        let tab = state.tab_mut();
                        tab.kv_state.selected_row = idx;
                        tab.kv_state.selected_col = target_col;
                        load_kv_cell_into_buf(state);
                        state.mode = InputMode::Insert;
                    }
                }
            }
        }
        RequestTab::Auth => {
            if let Some((kind, _)) = state
                .layout
                .auth_kind_rects
                .iter()
                .find(|(_, r)| rect_contains(*r, col, row))
                .copied()
            {
                let tab = state.tab_mut();
                tab.auth_form.kind = kind;
                tab.auth_form.field_idx = 0;
                tab.apply_forms_to_request();
                return;
            }
            if row >= state.layout.auth_fields_top_y {
                let field_idx = (row - state.layout.auth_fields_top_y) as usize;
                let max = state.tab().auth_form.field_count();
                if field_idx < max && state.tab().auth_form.kind != AuthKind::None {
                    state.tab_mut().auth_form.field_idx = field_idx;
                    state.mode = InputMode::Insert;
                }
            }
        }
        RequestTab::Tests => {
            if row >= state.layout.tests_rows_top_y {
                let idx = (row - state.layout.tests_rows_top_y) as usize;
                if let Some(expr) = state.tab().current_request.tests.get(idx).cloned() {
                    let tab = state.tab_mut();
                    tab.tests_selected = idx;
                    tab.tests_edit_buf.set_text(expr);
                    state.mode = InputMode::Insert;
                }
            }
        }
    }
}

fn handle_palette_mouse(
    mouse: MouseEvent,
    terminal: Option<&mut Terminal<CrosstermBackend<io::Stdout>>>,
    state: &mut AppState,
    client: &HttpClient,
    runtime: &mut RuntimeCtx,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> Result<()> {
    let col = mouse.column;
    let row = mouse.row;
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if !rect_contains(state.layout.modal_outer, col, row) {
                state.mode = InputMode::Normal;
            } else if rect_contains(state.layout.modal_left, col, row) {
                let idx = state.layout.modal_left_scroll
                    + row.saturating_sub(state.layout.modal_left.y) as usize;
                let actions = state.filtered_palette_actions();
                if let Some((action, _)) = actions.get(idx).copied() {
                    state.mode = InputMode::Normal;
                    execute_action(action, terminal, state, client, runtime, tx)?;
                }
            }
        }
        MouseEventKind::ScrollUp => {
            state.palette_selected = state.palette_selected.saturating_sub(1);
        }
        MouseEventKind::ScrollDown => {
            let len = state.filtered_palette_actions().len();
            if state.palette_selected + 1 < len {
                state.palette_selected += 1;
            }
        }
        _ => {}
    }
    Ok(())
}

fn handle_modal_mouse(
    mouse: MouseEvent,
    state: &mut AppState,
    runtime: &mut RuntimeCtx,
) -> Result<()> {
    let col = mouse.column;
    let row = mouse.row;
    let env_entry_counts: Vec<usize> = state
        .tab()
        .environments
        .iter()
        .map(|e| e.variables.len() + e.secrets.len())
        .collect();

    match &mut state.modal {
        ModalState::Help { scroll }
        | ModalState::ApiDiff { scroll, .. }
        | ModalState::ResponseCompare { scroll, .. } => match mouse.kind {
            MouseEventKind::ScrollUp => *scroll = scroll.saturating_sub(2),
            MouseEventKind::ScrollDown => *scroll = scroll.saturating_add(2),
            MouseEventKind::Down(MouseButton::Left)
                if !rect_contains(state.layout.modal_outer, col, row) =>
            {
                state.modal = ModalState::None;
            }
            _ => {}
        },
        ModalState::OpenApiExplorer {
            endpoints,
            selected,
            ..
        } => match mouse.kind {
            MouseEventKind::ScrollUp => *selected = selected.saturating_sub(1),
            MouseEventKind::ScrollDown => {
                if *selected + 1 < endpoints.len() {
                    *selected += 1;
                }
            }
            MouseEventKind::Down(MouseButton::Left)
                if !rect_contains(state.layout.modal_outer, col, row) =>
            {
                state.modal = ModalState::None;
            }
            _ => {}
        },
        ModalState::History {
            entries,
            selected,
            detail_scroll,
            ..
        } => match mouse.kind {
            MouseEventKind::ScrollUp => {
                if rect_contains(state.layout.modal_right, col, row) {
                    *detail_scroll = detail_scroll.saturating_sub(2);
                } else {
                    *selected = selected.saturating_sub(1);
                    *detail_scroll = 0;
                }
            }
            MouseEventKind::ScrollDown => {
                if rect_contains(state.layout.modal_right, col, row) {
                    *detail_scroll = detail_scroll.saturating_add(2);
                } else if *selected + 1 < entries.len() {
                    *selected += 1;
                    *detail_scroll = 0;
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if !rect_contains(state.layout.modal_outer, col, row) {
                    state.modal = ModalState::None;
                } else if rect_contains(state.layout.modal_left, col, row) {
                    let top = state.layout.modal_left.y.saturating_add(1);
                    if row >= top {
                        let idx = state.layout.modal_left_scroll + (row - top) as usize;
                        if idx < entries.len() {
                            if *selected == idx {
                                let chosen = entries[idx].clone();
                                state.modal = ModalState::None;
                                load_history_entry_into_editor(&chosen, state);
                            } else {
                                *selected = idx;
                                *detail_scroll = 0;
                            }
                        }
                    }
                }
            }
            _ => {}
        },
        ModalState::EnvManager {
            env_selected,
            entry_selected,
            focus,
            sub_modal: EnvManagerSubModal::None,
            ..
        } => {
            let env_len = env_entry_counts.len();
            if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                if !rect_contains(state.layout.modal_outer, col, row) {
                    state.modal = ModalState::None;
                } else if rect_contains(state.layout.modal_left, col, row) {
                    *focus = EnvManagerFocus::EnvList;
                    let top = state.layout.modal_left.y.saturating_add(1);
                    if row >= top {
                        let idx = state.layout.modal_left_scroll + (row - top) as usize;
                        if idx < env_len {
                            *env_selected = idx;
                            *entry_selected = 0;
                        }
                    }
                } else if rect_contains(state.layout.modal_right, col, row) {
                    *focus = EnvManagerFocus::Entries;
                    let top = state.layout.modal_right.y.saturating_add(1);
                    let entry_len = env_entry_counts.get(*env_selected).copied().unwrap_or(0);
                    if row >= top {
                        let idx = state.layout.modal_right_scroll + (row - top) as usize;
                        if idx < entry_len {
                            *entry_selected = idx;
                        }
                    }
                }
            }
        }
        ModalState::ProjectPicker { .. } => {
            handle_project_picker_mouse(mouse, state, runtime)?;
        }
        _ => {}
    }

    Ok(())
}

fn handle_project_picker_mouse(
    mouse: MouseEvent,
    state: &mut AppState,
    runtime: &mut RuntimeCtx,
) -> Result<()> {
    let col = mouse.column;
    let row = mouse.row;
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

    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if !rect_contains(state.layout.modal_outer, col, row) && allow_dismiss {
                state.pending_save_request = None;
                return Ok(());
            } else if rect_contains(state.layout.modal_input, col, row) {
                view = PickerView::PathInput;
                editing = true;
            } else if rect_contains(state.layout.modal_left, col, row) {
                view = PickerView::Recent;
                editing = false;
                let top = state.layout.modal_left.y.saturating_add(1);
                if row >= top {
                    let idx = state.layout.modal_left_scroll + (row - top) as usize;
                    if idx < recent.len() {
                        if recent_selected == idx {
                            let chosen = recent[idx].path.clone();
                            if let Some(msg) = try_open_project(&chosen, runtime)? {
                                error = Some(msg);
                            } else {
                                finish_open_project(state, runtime)?;
                                return Ok(());
                            }
                        } else {
                            recent_selected = idx;
                        }
                    }
                }
            } else if rect_contains(state.layout.modal_right, col, row) {
                view = PickerView::Browse;
                editing = false;
                let top = state.layout.modal_right.y.saturating_add(1);
                if row >= top {
                    let idx = state.layout.modal_right_scroll + (row - top) as usize;
                    if idx < dir_entries.len() {
                        if dir_selected == idx {
                            let item = dir_entries[idx].clone();
                            if item.is_xmres_project {
                                if let Some(msg) = try_open_project(&item.path, runtime)? {
                                    error = Some(msg);
                                } else {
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
                        } else {
                            dir_selected = idx;
                        }
                    }
                }
            }
        }
        MouseEventKind::ScrollUp => {
            if rect_contains(state.layout.modal_left, col, row) {
                recent_selected = recent_selected.saturating_sub(1);
            } else if rect_contains(state.layout.modal_right, col, row) {
                dir_selected = dir_selected.saturating_sub(1);
            }
        }
        MouseEventKind::ScrollDown => {
            if rect_contains(state.layout.modal_left, col, row)
                && recent_selected + 1 < recent.len()
            {
                recent_selected += 1;
            } else if rect_contains(state.layout.modal_right, col, row)
                && dir_selected + 1 < dir_entries.len()
            {
                dir_selected += 1;
            }
        }
        _ => {}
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
