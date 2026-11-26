use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, List, ListItem, Paragraph, Row, Table, Tabs, Wrap,
};
use xmres_core::{ApiKeyLocation, HttpMethod, SecretSource};

use crate::json_hl::highlight_json;
use crate::state::{
    AppState, AuthKind, EnvManagerFocus, EnvManagerSubModal, FocusPane, InputMode, ModalState,
    PickerView, RequestField, RequestTab, ResponseTab,
};
use crate::text_edit::TextBuffer;

pub fn draw(frame: &mut Frame, state: &mut AppState) {
    state.layout.project_tab_rects.clear();
    state.layout.req_tab_rects.clear();
    state.layout.resp_tab_rects.clear();

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(10),
            Constraint::Length(1),
        ])
        .split(frame.area());

    draw_top_bar(frame, root[0], state);

    let main_area = root[1];
    state.layout.main_area = main_area;
    match state.zoomed_pane {
        Some(FocusPane::Collections) => {
            state.layout.collections_pane = main_area;
            state.layout.request_pane = Rect::default();
            state.layout.response_pane = Rect::default();
            draw_collections(frame, main_area, state);
        }
        Some(FocusPane::Request) => {
            state.layout.collections_pane = Rect::default();
            state.layout.response_pane = Rect::default();
            state.layout.right_area = main_area;
            state.layout.request_pane = main_area;
            draw_request_pane(frame, main_area, state);
        }
        Some(FocusPane::Response) => {
            state.layout.collections_pane = Rect::default();
            state.layout.request_pane = Rect::default();
            state.layout.right_area = main_area;
            state.layout.response_pane = main_area;
            draw_response_pane(frame, main_area, state);
        }
        None => {
            if state.show_sidebar {
                let side = state.sidebar_pct.clamp(12, 60);
                let cols = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Percentage(side),
                        Constraint::Percentage(100 - side),
                    ])
                    .split(main_area);
                state.layout.collections_pane = cols[0];
                draw_collections(frame, cols[0], state);
                draw_right_workspace(frame, cols[1], state);
            } else {
                state.layout.collections_pane = Rect::default();
                draw_right_workspace(frame, main_area, state);
            }
        }
    }

    draw_footer(frame, root[2], state);

    match &state.modal {
        ModalState::None => {}
        ModalState::EnvManager { .. } => draw_env_manager_modal(frame, state),
        ModalState::ProjectPicker { .. } => draw_project_picker(frame, state),
        ModalState::NewRequest { .. } => draw_new_request_modal(frame, state),
        ModalState::RenameRequest { .. } => draw_rename_modal(frame, state),
        ModalState::ConfirmDelete { label, .. } => draw_confirm_delete_modal(frame, label),
        ModalState::Help => draw_help_modal(frame),
    }

    if state.mode == InputMode::CommandPalette {
        draw_command_palette(frame, state);
    } else if state.mode == InputMode::Insert
        && matches!(state.modal, ModalState::None)
        && let Some((_after, items)) = state.var_autocomplete_candidates()
    {
        draw_var_autocomplete(frame, state, &items);
    }
}

fn draw_top_bar(frame: &mut Frame, area: Rect, state: &mut AppState) {
    let env_name = state
        .active_environment()
        .map(|e| e.name.as_str())
        .unwrap_or("none");

    let env_label = format!(" Env: {env_name} ");
    let open_label = " [o] Open ";
    let help_label = " [?] Help ";

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(15),
            Constraint::Length(env_label.len() as u16 + 1),
            Constraint::Length(open_label.len() as u16 + 1),
            Constraint::Length(help_label.len() as u16),
        ])
        .split(area);

    state.layout.env_btn = cols[1];
    state.layout.open_btn = cols[2];
    state.layout.help_btn = cols[3];

    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(
            " xmres ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    let mut cur_x = cols[0].x.saturating_add(8);

    if state.tabs.is_empty() {
        let label = if state.project_loaded {
            format!(" {} ", state.project.name)
        } else {
            " Scratchpad ".to_string()
        };
        cur_x = cur_x.saturating_add(label.len() as u16);
        spans.push(Span::styled(
            label,
            Style::default()
                .fg(if state.project_loaded {
                    Color::White
                } else {
                    Color::Yellow
                })
                .add_modifier(Modifier::BOLD),
        ));
    } else {
        for (idx, tab) in state.tabs.iter().enumerate() {
            let is_active = idx == state.active_tab_idx;
            let label = format!(" {}:{} ", idx + 1, tab.project.name);
            let w = label.len() as u16;
            state.layout.project_tab_rects.push((
                idx,
                Rect {
                    x: cur_x,
                    y: cols[0].y,
                    width: w,
                    height: 1,
                },
            ));
            cur_x = cur_x.saturating_add(w + 1);
            let style = if is_active {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray).bg(Color::Rgb(36, 38, 48))
            };
            spans.push(Span::styled(label, style));
            spans.push(Span::raw(" "));
        }
    }

    let plus_label = " + ";
    state.layout.new_tab_btn = Rect {
        x: cur_x,
        y: cols[0].y,
        width: plus_label.len() as u16,
        height: 1,
    };
    spans.push(Span::styled(
        plus_label,
        Style::default()
            .fg(Color::Cyan)
            .bg(Color::Rgb(36, 38, 48))
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::raw(" "));

    if state.mode == InputMode::Insert {
        spans.push(Span::styled(
            " INSERT ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
    }

    if state.is_loading {
        spans.push(Span::styled(
            " SENDING... ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
        ));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(Color::Rgb(24, 24, 32))),
        cols[0],
    );

    frame.render_widget(
        Paragraph::new(Span::styled(
            env_label,
            Style::default()
                .fg(Color::Yellow)
                .bg(Color::Rgb(36, 36, 48)),
        )),
        cols[1],
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            open_label,
            Style::default().fg(Color::Cyan).bg(Color::Rgb(36, 36, 48)),
        )),
        cols[2],
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            help_label,
            Style::default().fg(Color::Gray).bg(Color::Rgb(36, 36, 48)),
        )),
        cols[3],
    );
}

fn draw_right_workspace(frame: &mut Frame, area: Rect, state: &mut AppState) {
    state.layout.right_area = area;
    let req_pct = state.request_pct.clamp(20, 80);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(req_pct),
            Constraint::Percentage(100 - req_pct),
        ])
        .split(area);
    state.layout.request_pane = rows[0];
    state.layout.response_pane = rows[1];

    draw_request_pane(frame, rows[0], state);
    draw_response_pane(frame, rows[1], state);
}

fn draw_collections(frame: &mut Frame, area: Rect, state: &mut AppState) {
    let active = state.focus == FocusPane::Collections;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(pane_border_style(active))
        .title(pane_title("[1] Collections", active));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    state.layout.collection_items_top_y = inner.y;

    let entries = state.flattened_entries();
    let items: Vec<ListItem> = if entries.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            " No requests yet. Press 'n'.",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let is_sel = i == state.selected_entry_idx;
                let line = Line::from(vec![
                    Span::styled(
                        if is_sel { "▸ " } else { "  " },
                        Style::default().fg(Color::Cyan),
                    ),
                    Span::styled(
                        format!("{:<6} ", e.request.method.as_str()),
                        Style::default()
                            .fg(method_color(e.request.method))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(&e.request.name),
                ]);
                let style = if is_sel {
                    Style::default().bg(Color::Rgb(40, 44, 58))
                } else {
                    Style::default()
                };
                ListItem::new(line).style(style)
            })
            .collect()
    };

    frame.render_widget(List::new(items), inner);
}

fn draw_request_pane(frame: &mut Frame, area: Rect, state: &mut AppState) {
    let active = state.focus == FocusPane::Request;
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(pane_border_style(active))
        .title(pane_title(
            &format!("[2] Request — {}", state.current_request.name),
            active,
        ));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // URL bar
            Constraint::Length(1), // divider
            Constraint::Length(1), // sub-tabs
            Constraint::Min(3),    // tab content
        ])
        .split(inner);

    // 1. Flat URL bar: [ METHOD ] [ URL ... ] [ SEND ]
    let method_str = format!(" {} ▾ ", state.current_request.method.as_str());
    let send_str = if state.is_loading {
        " CANCEL "
    } else {
        "  SEND  "
    };
    let url_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(method_str.len() as u16),
            Constraint::Min(10),
            Constraint::Length(send_str.len() as u16),
        ])
        .split(chunks[0]);

    state.layout.method_btn = url_cols[0];
    state.layout.url_box = url_cols[1];
    state.layout.send_btn = url_cols[2];

    frame.render_widget(
        Paragraph::new(Span::styled(
            method_str,
            Style::default()
                .fg(Color::Black)
                .bg(method_color(state.current_request.method))
                .add_modifier(Modifier::BOLD),
        )),
        url_cols[0],
    );

    let editing_url =
        active && state.mode == InputMode::Insert && state.active_field == RequestField::Url;
    let mut url_spans = vec![Span::raw(" ")];
    if state.url_buf.as_str().is_empty() && !editing_url {
        url_spans.push(Span::styled(
            "Enter URL (click or press 'u')...",
            Style::default().fg(Color::DarkGray),
        ));
    } else if editing_url {
        url_spans.extend(render_inline_with_cursor(&state.url_buf, true));
    } else {
        url_spans.extend(style_var_tokens(
            state.url_buf.as_str(),
            state.active_environment(),
        ));
    }
    let url_bg = if active && state.active_field == RequestField::Url {
        Color::Rgb(36, 40, 52)
    } else {
        Color::Rgb(28, 30, 38)
    };
    frame.render_widget(
        Paragraph::new(Line::from(url_spans)).style(Style::default().bg(url_bg)),
        url_cols[1],
    );

    if state.url_buf.as_str().contains("{{") {
        let preview_spans =
            render_resolved_preview(state.url_buf.as_str(), state.active_environment());
        frame.render_widget(Paragraph::new(Line::from(preview_spans)), chunks[1]);
    }

    let send_bg = if state.is_loading {
        Color::Red
    } else {
        Color::Green
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            send_str,
            Style::default()
                .fg(Color::Black)
                .bg(send_bg)
                .add_modifier(Modifier::BOLD),
        )),
        url_cols[2],
    );

    // 2. Subtle divider
    let div = "─".repeat(chunks[1].width as usize);
    frame.render_widget(
        Paragraph::new(Span::styled(div, Style::default().fg(Color::DarkGray))),
        chunks[1],
    );

    // 3. Sub-tabs with counts + clickable rects
    let mut tab_x = chunks[2].x;
    let mut tab_titles: Vec<Line> = Vec::new();
    for t in RequestTab::ALL {
        let label = match t {
            RequestTab::Headers if !state.current_request.headers.is_empty() => {
                format!(" {} ({}) ", t.title(), state.current_request.headers.len())
            }
            RequestTab::Query if !state.current_request.query.is_empty() => {
                format!(" {} ({}) ", t.title(), state.current_request.query.len())
            }
            RequestTab::Tests if !state.current_request.tests.is_empty() => {
                format!(" {} ({}) ", t.title(), state.current_request.tests.len())
            }
            _ => format!(" {} ", t.title()),
        };
        let w = label.len() as u16;
        state.layout.req_tab_rects.push((
            t,
            Rect {
                x: tab_x,
                y: chunks[2].y,
                width: w,
                height: 1,
            },
        ));
        tab_x = tab_x.saturating_add(w + 1);
        tab_titles.push(Line::from(label));
    }
    let selected_tab = RequestTab::ALL
        .iter()
        .position(|t| *t == state.request_tab)
        .unwrap_or(0);
    let tabs = Tabs::new(tab_titles)
        .select(selected_tab)
        .divider("│")
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_widget(tabs, chunks[2]);

    // 4. Structured Tab Content
    state.layout.req_content = chunks[3];
    let content_area = Rect {
        x: chunks[3].x.saturating_add(1),
        y: chunks[3].y.saturating_add(1),
        width: chunks[3].width.saturating_sub(2),
        height: chunks[3].height.saturating_sub(1),
    };

    match state.request_tab {
        RequestTab::Body => draw_body_tab(frame, content_area, state, active),
        RequestTab::Headers | RequestTab::Query => {
            draw_kv_table_tab(frame, content_area, state, active)
        }
        RequestTab::Auth => draw_auth_tab(frame, content_area, state, active),
        RequestTab::Tests => draw_tests_tab(frame, content_area, state, active),
    }
}

fn draw_body_tab(frame: &mut Frame, area: Rect, state: &AppState, pane_active: bool) {
    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.active_field == RequestField::TabContent;
    let text = if state.body_buf.as_str().is_empty() && !editing {
        Text::from(Span::styled(
            "Empty JSON body. Press 'b' or click here to edit, 'e' for $EDITOR.",
            Style::default().fg(Color::DarkGray),
        ))
    } else {
        render_multiline_with_cursor(&state.body_buf, editing)
    };
    frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
}

fn draw_kv_table_tab(frame: &mut Frame, area: Rect, state: &AppState, pane_active: bool) {
    let items = state.active_kv_list();
    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.active_field == RequestField::TabContent;

    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No entries yet. Press 'a' to add a row.",
                Style::default().fg(Color::DarkGray),
            )),
            area,
        );
        return;
    }

    let header = Row::new(vec![
        Cell::from("On").style(Style::default().fg(Color::DarkGray)),
        Cell::from("Key").style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("Value").style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
    ]);

    let rows: Vec<Row> = items
        .iter()
        .enumerate()
        .map(|(i, kv)| {
            let is_sel = i == state.kv_state.selected_row;
            let check = if kv.enabled { "[x]" } else { "[ ]" };

            let key_cell = if is_sel && editing && state.kv_state.selected_col == 0 {
                Cell::from(Line::from(render_inline_with_cursor(
                    &state.kv_state.edit_buf,
                    true,
                )))
            } else {
                let style = if is_sel && state.kv_state.selected_col == 0 {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                Cell::from(kv.key.as_str()).style(style)
            };

            let val_cell = if is_sel && editing && state.kv_state.selected_col == 1 {
                Cell::from(Line::from(render_inline_with_cursor(
                    &state.kv_state.edit_buf,
                    true,
                )))
            } else {
                let style = if is_sel && state.kv_state.selected_col == 1 {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                Cell::from(kv.value.as_str()).style(style)
            };

            let row_style = if is_sel {
                Style::default().bg(Color::Rgb(38, 42, 54))
            } else {
                Style::default()
            };
            Row::new(vec![Cell::from(check), key_cell, val_cell]).style(row_style)
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(4),
            Constraint::Percentage(38),
            Constraint::Percentage(58),
        ],
    )
    .header(header)
    .column_spacing(1);
    frame.render_widget(table, area);
}

fn draw_auth_tab(frame: &mut Frame, area: Rect, state: &AppState, pane_active: bool) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(area);

    let mut kind_spans = vec![Span::styled(
        "Type (Left/Right): ",
        Style::default().fg(Color::DarkGray),
    )];
    for k in AuthKind::ALL {
        let style = if k == state.auth_form.kind {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        kind_spans.push(Span::styled(format!(" {} ", k.title()), style));
        kind_spans.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(kind_spans)), chunks[0]);

    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.active_field == RequestField::TabContent;

    let mut lines: Vec<Line> = Vec::new();
    match state.auth_form.kind {
        AuthKind::None => {
            lines.push(Line::from(Span::styled(
                "No authentication configured.",
                Style::default().fg(Color::DarkGray),
            )));
        }
        AuthKind::Bearer => {
            lines.push(render_form_field(
                "Bearer Token",
                &state.auth_form.token,
                state.auth_form.field_idx == 0,
                editing && state.auth_form.field_idx == 0,
            ));
        }
        AuthKind::Basic => {
            lines.push(render_form_field(
                "Username    ",
                &state.auth_form.username,
                state.auth_form.field_idx == 0,
                editing && state.auth_form.field_idx == 0,
            ));
            lines.push(render_form_field(
                "Password    ",
                &state.auth_form.password,
                state.auth_form.field_idx == 1,
                editing && state.auth_form.field_idx == 1,
            ));
        }
        AuthKind::ApiKey => {
            lines.push(render_form_field(
                "Key Name    ",
                &state.auth_form.api_key,
                state.auth_form.field_idx == 0,
                editing && state.auth_form.field_idx == 0,
            ));
            lines.push(render_form_field(
                "Key Value   ",
                &state.auth_form.api_value,
                state.auth_form.field_idx == 1,
                editing && state.auth_form.field_idx == 1,
            ));
            let loc = match state.auth_form.api_location {
                ApiKeyLocation::Header => "Header",
                ApiKeyLocation::Query => "Query Param",
            };
            lines.push(Line::from(vec![
                Span::styled("Add To      : ", Style::default().fg(Color::Cyan)),
                Span::styled(
                    format!("{loc} (press 'x' to toggle)"),
                    Style::default().fg(Color::Gray),
                ),
            ]));
        }
    }

    frame.render_widget(Paragraph::new(lines), chunks[1]);
}

fn render_form_field(
    label: &str,
    buf: &TextBuffer,
    selected: bool,
    editing: bool,
) -> Line<'static> {
    let mut spans = vec![Span::styled(
        format!("{label}: "),
        Style::default().fg(if selected { Color::Yellow } else { Color::Cyan }),
    )];
    if buf.as_str().is_empty() && !editing {
        spans.push(Span::styled(
            "(empty - press Enter to edit)",
            Style::default().fg(Color::DarkGray),
        ));
    } else {
        spans.extend(render_inline_with_cursor(buf, editing));
    }
    Line::from(spans)
}

fn draw_tests_tab(frame: &mut Frame, area: Rect, state: &AppState, pane_active: bool) {
    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.active_field == RequestField::TabContent;

    if state.current_request.tests.is_empty() && !editing {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No assertions yet. Press 'a' to add (e.g. `status == 200`).",
                Style::default().fg(Color::DarkGray),
            )),
            area,
        );
        return;
    }

    let items: Vec<ListItem> = state
        .current_request
        .tests
        .iter()
        .enumerate()
        .map(|(i, expr)| {
            let is_sel = i == state.tests_selected;
            if is_sel && editing {
                let mut spans = vec![Span::styled("▸ ", Style::default().fg(Color::Yellow))];
                spans.extend(render_inline_with_cursor(&state.tests_edit_buf, true));
                ListItem::new(Line::from(spans))
            } else {
                let style = if is_sel {
                    Style::default()
                        .bg(Color::Rgb(38, 42, 54))
                        .fg(Color::Yellow)
                } else {
                    Style::default()
                };
                ListItem::new(format!("  {expr}")).style(style)
            }
        })
        .collect();
    frame.render_widget(List::new(items), area);
}

fn draw_response_pane(frame: &mut Frame, area: Rect, state: &mut AppState) {
    let active = state.focus == FocusPane::Response;

    let title_line = match &state.last_result {
        Some(res) => match &res.response {
            Some(resp) => {
                let status_color = match resp.status {
                    200..=299 => Color::Green,
                    300..=399 => Color::Cyan,
                    400..=499 => Color::Yellow,
                    _ => Color::Red,
                };
                Line::from(vec![
                    Span::styled(
                        "[3] Response ",
                        if active {
                            Style::default()
                                .fg(Color::Cyan)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(Color::Gray)
                        },
                    ),
                    Span::styled(
                        format!(" {} {} ", resp.status, resp.status_text),
                        Style::default()
                            .fg(Color::Black)
                            .bg(status_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!(
                        " {}ms • {}B • {} ",
                        resp.duration_ms, resp.size_bytes, resp.protocol
                    )),
                ])
            }
            None => Line::from(vec![
                Span::raw("[3] Response "),
                Span::styled(
                    " ERROR ",
                    Style::default()
                        .fg(Color::White)
                        .bg(Color::Red)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!(" {}ms ", res.duration_ms)),
            ]),
        },
        None => pane_title("[3] Response", active),
    };

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(pane_border_style(active))
        .title(title_line);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3)])
        .split(inner);

    let mut tab_x = chunks[0].x;
    let mut tab_titles: Vec<Line> = Vec::new();
    for t in ResponseTab::ALL {
        let label = format!(" {} ", t.title());
        let w = label.len() as u16;
        state.layout.resp_tab_rects.push((
            t,
            Rect {
                x: tab_x,
                y: chunks[0].y,
                width: w,
                height: 1,
            },
        ));
        tab_x = tab_x.saturating_add(w + 1);
        tab_titles.push(Line::from(label));
    }

    let selected_tab = ResponseTab::ALL
        .iter()
        .position(|t| *t == state.response_tab)
        .unwrap_or(0);
    let tabs = Tabs::new(tab_titles)
        .select(selected_tab)
        .divider("│")
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_widget(tabs, chunks[0]);

    let content_area = Rect {
        x: chunks[1].x.saturating_add(1),
        y: chunks[1].y.saturating_add(1),
        width: chunks[1].width.saturating_sub(2),
        height: chunks[1].height.saturating_sub(1),
    };

    let body_widget_text: Text = match state.response_tab {
        ResponseTab::Curl => Text::from(xmres_core::curl::to_curl(&state.current_request)),
        ResponseTab::Body => match &state.last_result {
            None => Text::from(Span::styled(
                "No response yet. Press 'r' or click SEND.",
                Style::default().fg(Color::DarkGray),
            )),
            Some(res) => {
                if let Some(err) = &res.error {
                    Text::from(Span::styled(
                        format!("Request Error:\n{err}"),
                        Style::default().fg(Color::Red),
                    ))
                } else if let Some(resp) = &res.response {
                    if let Some(pretty) = resp.pretty_json() {
                        Text::from(highlight_json(&pretty))
                    } else {
                        Text::from(resp.body_text().into_owned())
                    }
                } else {
                    Text::default()
                }
            }
        },
        ResponseTab::Headers => match &state.last_result {
            Some(res) if res.response.is_some() => {
                let lines: Vec<Line> = res
                    .response
                    .as_ref()
                    .unwrap()
                    .headers
                    .iter()
                    .map(|(k, v)| {
                        Line::from(vec![
                            Span::styled(format!("{k}: "), Style::default().fg(Color::Cyan)),
                            Span::raw(v.clone()),
                        ])
                    })
                    .collect();
                Text::from(lines)
            }
            _ => Text::from(Span::styled(
                "No headers.",
                Style::default().fg(Color::DarkGray),
            )),
        },
        ResponseTab::Tests => match &state.last_result {
            Some(res) if !res.assertions.is_empty() => {
                let lines: Vec<Line> = res
                    .assertions
                    .iter()
                    .map(|a| {
                        let (tag, color) = if a.passed {
                            ("PASS", Color::Green)
                        } else {
                            ("FAIL", Color::Red)
                        };
                        Line::from(vec![
                            Span::styled(
                                format!("[{tag}] "),
                                Style::default().fg(color).add_modifier(Modifier::BOLD),
                            ),
                            Span::raw(format!("{} -- {}", a.expression, a.message)),
                        ])
                    })
                    .collect();
                Text::from(lines)
            }
            _ => Text::from(Span::styled(
                "No assertions evaluated.",
                Style::default().fg(Color::DarkGray),
            )),
        },
    };

    let (display_text, total_matches) = if !state.response_search_query.is_empty() {
        highlight_search_in_text(body_widget_text, &state.response_search_query)
    } else {
        (body_widget_text, 0)
    };
    let total_lines = display_text.lines.len().max(1);
    let cur_line = (state.response_scroll as usize + 1).min(total_lines);

    let mut status_badges = vec![Span::styled(
        format!(" L{cur_line}/{total_lines} "),
        Style::default().fg(Color::DarkGray),
    )];
    if !state.response_wrap {
        status_badges.push(Span::styled(
            " [NOWRAP] ",
            Style::default().fg(Color::Yellow),
        ));
    }
    if state.zoomed_pane == Some(FocusPane::Response) {
        status_badges.push(Span::styled(
            " [ZOOM] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let badge_line = Line::from(status_badges);
    let badge_w = badge_line.width() as u16;
    if area.width > badge_w + 2 {
        frame.render_widget(
            Paragraph::new(badge_line),
            Rect {
                x: area.x + area.width - badge_w - 1,
                y: area.y,
                width: badge_w,
                height: 1,
            },
        );
    }

    let show_search_bar = state.response_search_active || !state.response_search_query.is_empty();
    let (body_rect, search_rect) = if show_search_bar && content_area.height > 2 {
        (
            Rect {
                height: content_area.height - 1,
                ..content_area
            },
            Some(Rect {
                x: content_area.x,
                y: content_area.y + content_area.height - 1,
                width: content_area.width,
                height: 1,
            }),
        )
    } else {
        (content_area, None)
    };

    let hscroll = if state.response_wrap {
        0
    } else {
        state.response_hscroll
    };
    let mut para = Paragraph::new(display_text).scroll((state.response_scroll, hscroll));
    if state.response_wrap {
        para = para.wrap(Wrap { trim: false });
    }
    frame.render_widget(para, body_rect);

    if let Some(s_rect) = search_rect {
        let mut spans = vec![Span::styled(
            " / ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )];
        spans.push(Span::raw(" "));
        if state.response_search_active {
            spans.extend(render_inline_with_cursor(&state.response_search_buf, true));
        } else {
            spans.push(Span::styled(
                state.response_search_query.clone(),
                Style::default().fg(Color::Yellow),
            ));
        }
        let match_info = if total_matches > 0 {
            let cur = (state.response_search_match_idx % total_matches) + 1;
            format!("  [{cur}/{total_matches}]  (n/N: Next/Prev, Esc: Clear)")
        } else if !state.response_search_query.is_empty() {
            "  [0 matches]  (Esc: Clear)".to_string()
        } else {
            "  (Enter: Find, Esc: Cancel)".to_string()
        };
        spans.push(Span::styled(match_info, Style::default().fg(Color::Gray)));
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(Color::Rgb(30, 34, 46))),
            s_rect,
        );
    }
}

fn highlight_search_in_text<'a>(text: Text<'a>, query: &str) -> (Text<'a>, usize) {
    let q_lower = query.to_lowercase();
    if q_lower.is_empty() {
        return (text, 0);
    }
    let mut total_matches = 0usize;
    let mut new_lines = Vec::with_capacity(text.lines.len());
    for line in text.lines {
        let mut new_spans = Vec::new();
        for span in line.spans {
            let content = span.content.as_ref();
            let lower = content.to_lowercase();
            let mut pos = 0usize;
            while let Some(rel) = lower[pos..].find(&q_lower) {
                let start = pos + rel;
                let end = (start + q_lower.len()).min(content.len());
                if start > pos {
                    new_spans.push(Span::styled(content[pos..start].to_string(), span.style));
                }
                if content.is_char_boundary(start) && content.is_char_boundary(end) {
                    new_spans.push(Span::styled(
                        content[start..end].to_string(),
                        Style::default()
                            .bg(Color::Yellow)
                            .fg(Color::Black)
                            .add_modifier(Modifier::BOLD),
                    ));
                    total_matches += 1;
                }
                pos = end;
            }
            if pos < content.len() {
                new_spans.push(Span::styled(content[pos..].to_string(), span.style));
            }
        }
        new_lines.push(Line::from(new_spans));
    }
    (Text::from(new_lines), total_matches)
}

fn draw_footer(frame: &mut Frame, area: Rect, state: &AppState) {
    let contextual = match (state.mode, state.focus, state.request_tab) {
        (InputMode::Insert, _, _) => "Esc: Done editing  •  Arrows: Move cursor  •  Ctrl+S: Save",
        (_, FocusPane::Collections, _) => {
            "Enter: Load  •  n: New  •  R: Rename  •  d: Delete  •  \\: Hide sidebar"
        }
        (_, FocusPane::Request, RequestTab::Headers | RequestTab::Query) => {
            "Tab: Sub-tab  •  a: Add row  •  Enter: Edit  •  x: Toggle  •  d: Del  •  r: Send"
        }
        (_, FocusPane::Request, RequestTab::Auth) => {
            "Tab: Sub-tab  •  Left/Right: Auth type  •  Enter: Edit  •  r: Send"
        }
        (_, FocusPane::Request, RequestTab::Tests) => {
            "Tab: Sub-tab  •  a: Add assertion  •  Enter: Edit  •  d: Del  •  r: Send"
        }
        (_, FocusPane::Request, RequestTab::Body) => {
            "Tab: Sub-tab  •  u: Edit URL  •  b: Edit Body  •  e: $EDITOR  •  r: Send"
        }
        (_, FocusPane::Response, _) => {
            "Tab: Sub-tab  •  j/k or Scroll: Scroll  •  1-3: Pane  •  r: Resend"
        }
    };

    let text = if state.status_message.is_empty() {
        format!(" {contextual}")
    } else {
        format!(" {}  │  {}", state.status_message, contextual)
    };
    frame.render_widget(
        Paragraph::new(text).style(Style::default().fg(Color::Gray).bg(Color::Rgb(24, 24, 32))),
        area,
    );
}

fn draw_project_picker(frame: &mut Frame, state: &AppState) {
    let ModalState::ProjectPicker {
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
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect(82, 74, frame.area());
    frame.render_widget(Clear, area);

    let mode_tag = if *editing { "INSERT" } else { "NORMAL" };
    let title = if state.pending_save_request.is_some() {
        format!(" Choose or Init Project to Save Request [{mode_tag}] ")
    } else if *allow_dismiss {
        format!(" Open / Initialize Project [{mode_tag}] ")
    } else {
        format!(" Welcome to xmres — Open, Init, or Scratchpad [{mode_tag}] ")
    };
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(title);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(2),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!(" Current: {}", cwd.display()))
            .style(Style::default().fg(Color::Gray)),
        chunks[0],
    );

    let input_active = *view == PickerView::PathInput;
    let input_style = if input_active {
        Style::default().fg(if *editing {
            Color::Green
        } else {
            Color::Yellow
        })
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let mut input_spans = vec![Span::raw(" ")];
    input_spans.extend(render_inline_with_cursor(
        path_input,
        input_active && *editing,
    ));
    frame.render_widget(
        Paragraph::new(Line::from(input_spans)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(input_style)
                .title("[1] Project Path"),
        ),
        chunks[1],
    );

    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(chunks[2]);

    let recent_active = *view == PickerView::Recent;
    let recent_items: Vec<ListItem> = if recent.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            " (no recent projects)",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        recent
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let is_sel = recent_active && i == *recent_selected;
                let style = if is_sel {
                    Style::default().bg(Color::DarkGray).fg(Color::Yellow)
                } else {
                    Style::default()
                };
                ListItem::new(format!(" {} ({})", p.name, p.path.display())).style(style)
            })
            .collect()
    };
    frame.render_widget(
        List::new(recent_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(if recent_active {
                    Style::default().fg(Color::Yellow)
                } else {
                    Style::default().fg(Color::DarkGray)
                })
                .title("[2] Recent Projects"),
        ),
        panes[0],
    );

    let browse_active = *view == PickerView::Browse;
    let dir_items: Vec<ListItem> = if dir_entries.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            " (no subfolders — Backspace for parent)",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        dir_entries
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let is_sel = browse_active && i == *dir_selected;
                let badge = if d.is_xmres_project {
                    Span::styled(
                        " [xmres]",
                        Style::default()
                            .fg(Color::Green)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::raw("")
                };
                let line = Line::from(vec![
                    Span::raw(if is_sel { "▸ " } else { "  " }),
                    Span::raw(format!("{}/", d.name)),
                    badge,
                ]);
                let style = if is_sel {
                    Style::default().bg(Color::DarkGray)
                } else {
                    Style::default()
                };
                ListItem::new(line).style(style)
            })
            .collect()
    };
    frame.render_widget(
        List::new(dir_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(if browse_active {
                    Style::default().fg(Color::Yellow)
                } else {
                    Style::default().fg(Color::DarkGray)
                })
                .title(format!("[3] Browse: {}", browse_dir.display())),
        ),
        panes[1],
    );

    let footer_msg = if let Some(err) = error {
        Line::from(Span::styled(
            format!(" Error: {err}"),
            Style::default().fg(Color::Red),
        ))
    } else if *editing {
        Line::from(" Esc: Normal mode  •  Ctrl+Space: Autocomplete  •  Enter: Open")
    } else {
        Line::from(
            " 1-3/Tab: Panel  •  i: Edit Path  •  Enter: Open  •  Ctrl+N: Init  •  Esc/x: Scratchpad",
        )
    };
    frame.render_widget(
        Paragraph::new(footer_msg).wrap(Wrap { trim: false }),
        chunks[3],
    );
}

fn draw_new_request_modal(frame: &mut Frame, state: &AppState) {
    let ModalState::NewRequest {
        name,
        collection,
        active_field,
        editing,
    } = &state.modal
    else {
        return;
    };

    let mode_tag = if *editing { "INSERT" } else { "NORMAL" };
    let area = centered_rect(58, 38, frame.area());
    frame.render_widget(Clear, area);
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(format!(" New Request [{mode_tag}] "));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(1),
        ])
        .split(inner);

    let name_style = if *active_field == 0 {
        Style::default().fg(if *editing {
            Color::Green
        } else {
            Color::Yellow
        })
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let col_style = if *active_field == 1 {
        Style::default().fg(if *editing {
            Color::Green
        } else {
            Color::Yellow
        })
    } else {
        Style::default().fg(Color::DarkGray)
    };

    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(
            name,
            *active_field == 0 && *editing,
        )))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(name_style)
                .title("[1] Request Name"),
        ),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(
            collection,
            *active_field == 1 && *editing,
        )))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(col_style)
                .title("[2] Collection ID"),
        ),
        chunks[1],
    );
    let hint = if *editing {
        " Esc: Normal mode  •  Enter: Confirm"
    } else {
        " 1-2 / Tab: Field  •  i: Edit  •  Enter: Create  •  Esc: Cancel"
    };
    frame.render_widget(
        Paragraph::new(hint).style(Style::default().fg(Color::Gray)),
        chunks[2],
    );
}

fn draw_var_autocomplete(
    frame: &mut Frame,
    state: &AppState,
    items: &[(bool, String, String)],
) {
    let max_visible = items.len().min(7) as u16;
    let popup_h = max_visible + 2;
    let popup_w = 48u16.min(frame.area().width.saturating_sub(2));

    let (x, y) = if state.active_field == RequestField::Url && state.layout.url_box.width > 0 {
        (
            state.layout.url_box.x,
            state.layout.url_box.y.saturating_add(2),
        )
    } else {
        (
            state.layout.request_pane.x.saturating_add(2),
            state.layout.request_pane.y.saturating_add(5),
        )
    };
    let clamped_x = x.min(frame.area().width.saturating_sub(popup_w));
    let clamped_y = y.min(frame.area().height.saturating_sub(popup_h));
    let area = Rect::new(clamped_x, clamped_y, popup_w, popup_h);
    frame.render_widget(Clear, area);

    let selected = state.var_ac_selected.min(items.len() - 1);
    let list_items: Vec<ListItem> = items
        .iter()
        .enumerate()
        .take(max_visible as usize)
        .map(|(i, (is_sec, k, v))| {
            let badge = if *is_sec { "[SEC]" } else { "[VAR]" };
            let style = if i == selected {
                Style::default()
                    .bg(Color::DarkGray)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else if *is_sec {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default().fg(Color::Green)
            };
            ListItem::new(format!(" {badge} {k} = {v}")).style(style)
        })
        .collect();

    frame.render_widget(
        List::new(list_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" Variables (Tab/Enter: Insert, Esc: Hide) "),
        ),
        area,
    );
}

fn lookup_env_token<'a>(
    raw_name: &str,
    env: Option<&'a xmres_core::Environment>,
) -> Option<Result<&'a str, ()>> {
    let env = env?;
    let stripped = raw_name.strip_prefix("env.").unwrap_or(raw_name);
    if let Some(v) = env
        .variables
        .get(raw_name)
        .or_else(|| env.variables.get(stripped))
    {
        return Some(Ok(v.as_str()));
    }
    if env.secrets.contains_key(raw_name) || env.secrets.contains_key(stripped) {
        return Some(Err(()));
    }
    None
}

fn style_var_tokens(input: &str, env: Option<&xmres_core::Environment>) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        if start > 0 {
            spans.push(Span::raw(rest[..start].to_string()));
        }
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let token = &rest[start..start + 2 + end + 2];
            let name = after[..end].trim();
            let color = match lookup_env_token(name, env) {
                Some(Ok(_)) => Color::Green,
                Some(Err(())) => Color::Yellow,
                None => Color::Red,
            };
            spans.push(Span::styled(
                token.to_string(),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));
            rest = &after[end + 2..];
        } else {
            spans.push(Span::raw(rest[start..].to_string()));
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        spans.push(Span::raw(rest.to_string()));
    }
    spans
}

fn render_resolved_preview(
    input: &str,
    env: Option<&xmres_core::Environment>,
) -> Vec<Span<'static>> {
    let mut spans = vec![Span::styled(" ↳ ", Style::default().fg(Color::DarkGray))];
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        if start > 0 {
            spans.push(Span::styled(
                rest[..start].to_string(),
                Style::default().fg(Color::Gray),
            ));
        }
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let token = &rest[start..start + 2 + end + 2];
            let name = after[..end].trim();
            match lookup_env_token(name, env) {
                Some(Ok(val)) => spans.push(Span::styled(
                    val.to_string(),
                    Style::default().fg(Color::Green),
                )),
                Some(Err(())) => spans.push(Span::styled(
                    "••••".to_string(),
                    Style::default().fg(Color::Yellow),
                )),
                None => spans.push(Span::styled(
                    token.to_string(),
                    Style::default().fg(Color::Red),
                )),
            }
            rest = &after[end + 2..];
        } else {
            spans.push(Span::styled(
                rest[start..].to_string(),
                Style::default().fg(Color::Gray),
            ));
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        spans.push(Span::styled(
            rest.to_string(),
            Style::default().fg(Color::Gray),
        ));
    }
    spans
}

fn draw_env_manager_modal(frame: &mut Frame, state: &AppState) {
    let ModalState::EnvManager {
        env_selected,
        entry_selected,
        focus,
        sub_modal,
        error,
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect(82, 76, frame.area());
    frame.render_widget(Clear, area);

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" Environment Manager (Tab: Switch Pane, Esc: Close) ");
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let vsplit = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(2)])
        .split(inner);

    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(34), Constraint::Percentage(66)])
        .split(vsplit[0]);

    let default_env = state.project.default_environment.as_deref();
    let env_items: Vec<ListItem> = state
        .environments
        .iter()
        .enumerate()
        .map(|(i, env)| {
            let active_mark = if i == state.active_env_idx { "●" } else { " " };
            let default_mark = if default_env == Some(env.name.as_str()) {
                " ★"
            } else {
                ""
            };
            let style = if i == *env_selected {
                Style::default()
                    .bg(Color::DarkGray)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else if i == state.active_env_idx {
                Style::default().fg(Color::Green)
            } else {
                Style::default()
            };
            ListItem::new(format!(
                " {active_mark} {}{default_mark} ({})",
                env.name,
                env.variables.len() + env.secrets.len()
            ))
            .style(style)
        })
        .collect();

    let left_border = if *focus == EnvManagerFocus::EnvList {
        Color::Cyan
    } else {
        Color::DarkGray
    };
    frame.render_widget(
        List::new(env_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(left_border))
                .title(" Environments "),
        ),
        panes[0],
    );

    let selected_env = state.environments.get(*env_selected);
    let right_title = match selected_env {
        Some(e) => format!(" Variables & Secrets: {} ", e.name),
        None => " Variables & Secrets ".to_string(),
    };
    let mut entry_items: Vec<ListItem> = Vec::new();
    if let Some(env) = selected_env {
        let mut rows: Vec<(bool, &str, String)> = env
            .variables
            .iter()
            .map(|(k, v)| (false, k.as_str(), v.clone()))
            .chain(
                env.secrets
                    .iter()
                    .map(|(k, r)| (true, k.as_str(), format!("•••• ({:?})", r.source))),
            )
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));

        for (i, (is_sec, k, v)) in rows.into_iter().enumerate() {
            let badge = if is_sec { "[SEC]" } else { "[VAR]" };
            let line_text = format!(" {badge} {k} = {v}");
            let style = if *focus == EnvManagerFocus::Entries && i == *entry_selected {
                Style::default()
                    .bg(Color::DarkGray)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else if is_sec {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default()
            };
            entry_items.push(ListItem::new(line_text).style(style));
        }
    }
    if entry_items.is_empty() {
        entry_items.push(
            ListItem::new("  (empty — press 'a' to add variable, 's' to add secret)")
                .style(Style::default().fg(Color::DarkGray)),
        );
    }

    let right_border = if *focus == EnvManagerFocus::Entries {
        Color::Cyan
    } else {
        Color::DarkGray
    };
    frame.render_widget(
        List::new(entry_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(right_border))
                .title(right_title),
        ),
        panes[1],
    );

    let hint = match focus {
        EnvManagerFocus::EnvList => {
            " Enter: Activate | n: New | r: Rename | d: Delete | *: Set Default | Tab: Entries"
        }
        EnvManagerFocus::Entries => {
            " a: Add Var | s: Add Secret | Enter/e: Edit | d: Delete | Tab: Environments"
        }
    };
    let footer_lines = if let Some(err) = error {
        vec![
            Line::from(Span::styled(
                format!(" Error: {err}"),
                Style::default().fg(Color::Red),
            )),
            Line::from(Span::styled(hint, Style::default().fg(Color::Gray))),
        ]
    } else {
        vec![
            Line::from(Span::styled(
                " ● Active   ★ Default",
                Style::default().fg(Color::Green),
            )),
            Line::from(Span::styled(hint, Style::default().fg(Color::Gray))),
        ]
    };
    frame.render_widget(Paragraph::new(footer_lines), vsplit[1]);

    match sub_modal {
        EnvManagerSubModal::None => {}
        EnvManagerSubModal::CreateEnv { name } => {
            let box_area = centered_rect(46, 22, frame.area());
            frame.render_widget(Clear, box_area);
            frame.render_widget(
                Paragraph::new(Line::from(render_inline_with_cursor(name, true))).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Green))
                        .title(" New Environment (Enter: Create, Esc: Cancel) "),
                ),
                box_area,
            );
        }
        EnvManagerSubModal::RenameEnv { old_name, name } => {
            let box_area = centered_rect(46, 22, frame.area());
            frame.render_widget(Clear, box_area);
            frame.render_widget(
                Paragraph::new(Line::from(render_inline_with_cursor(name, true))).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Yellow))
                        .title(format!(
                            " Rename `{old_name}` (Enter: Save, Esc: Cancel) "
                        )),
                ),
                box_area,
            );
        }
        EnvManagerSubModal::ConfirmDeleteEnv { name } => {
            draw_confirm_delete_modal(frame, &format!("environment `{name}`"));
        }
        EnvManagerSubModal::ConfirmDeleteEntry { is_secret, key } => {
            let kind = if *is_secret { "secret" } else { "variable" };
            draw_confirm_delete_modal(frame, &format!("{kind} `{key}`"));
        }
        EnvManagerSubModal::EditVar {
            original_key,
            key,
            value,
            active_field,
        } => {
            let box_area = centered_rect(56, 30, frame.area());
            frame.render_widget(Clear, box_area);
            let title = if original_key.is_some() {
                " Edit Variable (Tab: Field, Enter: Save, Esc: Cancel) "
            } else {
                " New Variable (Tab: Field, Enter: Save, Esc: Cancel) "
            };
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(" Key:   ", Style::default().fg(Color::Cyan)),
                ]),
                Line::from(vec![
                    Span::raw(" "),
                ]),
                Line::from(vec![
                    Span::styled(" Value: ", Style::default().fg(Color::Cyan)),
                ]),
            ];
            lines[0].spans.extend(render_inline_with_cursor(key, *active_field == 0));
            lines[2].spans.extend(render_inline_with_cursor(value, *active_field == 1));
            frame.render_widget(
                Paragraph::new(lines).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Green))
                        .title(title),
                ),
                box_area,
            );
        }
        EnvManagerSubModal::EditSecret {
            original_key,
            key,
            value,
            source,
            active_field,
        } => {
            let box_area = centered_rect(60, 34, frame.area());
            frame.render_widget(Clear, box_area);
            let title = if original_key.is_some() {
                " Edit Secret (Tab: Field, Enter: Save, Esc: Cancel) "
            } else {
                " New Secret (Tab: Field, Enter: Save, Esc: Cancel) "
            };
            let masked_val = TextBuffer::from_text("•".repeat(value.as_str().chars().count()));
            let src_label = match source {
                SecretSource::Auto => "Auto (Env -> Keyring -> .secrets.local)",
                SecretSource::File => "File (.xmres/.secrets.local)",
                SecretSource::Keyring => "Keyring (OS Keychain)",
                SecretSource::Env => "Env (System env var only)",
            };
            let mut key_line = vec![Span::styled(" Key:    ", Style::default().fg(Color::Cyan))];
            key_line.extend(render_inline_with_cursor(key, *active_field == 0));

            let mut val_line = vec![Span::styled(" Value:  ", Style::default().fg(Color::Cyan))];
            if *active_field == 1 {
                val_line.extend(render_inline_with_cursor(&masked_val, true));
            } else if value.as_str().is_empty() && original_key.is_some() {
                val_line.push(Span::styled(
                    "(leave empty to keep existing)",
                    Style::default().fg(Color::DarkGray),
                ));
            } else {
                val_line.extend(render_inline_with_cursor(&masked_val, false));
            }

            let src_style = if *active_field == 2 {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let src_line = vec![
                Span::styled(" Source: ", Style::default().fg(Color::Cyan)),
                Span::styled(format!("< {src_label} >"), src_style),
            ];

            let lines = vec![
                Line::from(key_line),
                Line::from(""),
                Line::from(val_line),
                Line::from(""),
                Line::from(src_line),
            ];
            frame.render_widget(
                Paragraph::new(lines).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Yellow))
                        .title(title),
                ),
                box_area,
            );
        }
    }
}

fn draw_rename_modal(frame: &mut Frame, state: &AppState) {
    let ModalState::RenameRequest { name, editing, .. } = &state.modal else {
        return;
    };
    let mode_tag = if *editing { "INSERT" } else { "NORMAL" };
    let area = centered_rect(52, 24, frame.area());
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(name, *editing))).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(if *editing {
                    Color::Green
                } else {
                    Color::Yellow
                }))
                .title(format!(
                    " Rename Request [{mode_tag}] (i: Edit, Enter: Save, Esc: Back) "
                )),
        ),
        area,
    );
}

fn draw_confirm_delete_modal(frame: &mut Frame, label: &str) {
    let area = centered_rect(50, 22, frame.area());
    frame.render_widget(Clear, area);
    let text =
        format!("\n Delete `{label}`?\n\n Press 'y' or Enter to confirm, 'n' or Esc to cancel.");
    frame.render_widget(
        Paragraph::new(text).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Red))
                .title(" Confirm Delete "),
        ),
        area,
    );
}

fn draw_help_modal(frame: &mut Frame) {
    let area = centered_rect(70, 72, frame.area());
    frame.render_widget(Clear, area);
    let lines = vec![
        Line::from(Span::styled(
            " Navigation & Mouse",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  Mouse Click      Click any pane, tab, collection item, Env, or SEND"),
        Line::from("  1 / 2 / 3        Focus [1] Collections, [2] Request, [3] Response"),
        Line::from("  Tab / Shift+Tab  Cycle sub-tabs inside active pane"),
        Line::from("  \\                Toggle Collections sidebar"),
        Line::from("  z / f            Zoom / Unzoom active pane (Fullscreen)"),
        Line::from("  w / / / n / N    Response: Toggle Wrap / Search / Next / Prev match"),
        Line::from("  PgUp/Dn / g / G  Response: Page scroll / Top / Bottom"),
        Line::from("  Ctrl+Arrows / =  Resize panes / Reset pane sizes (or drag borders)"),
        Line::from(""),
        Line::from(Span::styled(
            " Editing & Requests",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  u / b / Enter    Edit URL / Body / selected table cell or field"),
        Line::from("  a / x / d        Add / Toggle / Delete row in Headers, Query, Tests"),
        Line::from("  Left / Right     Switch Auth type (when on Auth tab)"),
        Line::from("  e / m / E        $EDITOR / Cycle HTTP method / Environment Manager"),
        Line::from("  r / F5           Send HTTP request (Esc cancels in-flight)"),
        Line::from(""),
        Line::from(Span::styled(
            " Project & App",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  o                Open / Add Project tab"),
        Line::from("  [ / ] / Alt+1..9 Switch between open Project tabs"),
        Line::from("  Ctrl+W           Close active Project tab"),
        Line::from("  n / s / Ctrl+S   New Request / Save Request"),
        Line::from("  R / d            Rename / Delete selected Request in Collections"),
        Line::from("  Ctrl+P / ? / q   Command Palette / Help / Quit"),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" xmres Help (Esc or ? to close) "),
        ),
        area,
    );
}

fn draw_command_palette(frame: &mut Frame, state: &AppState) {
    let area = centered_rect(60, 45, frame.area());
    frame.render_widget(Clear, area);

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" Command Palette (Esc to close) ");
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!("> {}", state.palette_query)),
        chunks[0],
    );

    let actions = state.filtered_palette_actions();
    let items: Vec<ListItem> = actions
        .iter()
        .enumerate()
        .map(|(i, (_, label))| {
            let style = if i == state.palette_selected {
                Style::default().bg(Color::DarkGray).fg(Color::Yellow)
            } else {
                Style::default()
            };
            ListItem::new(*label).style(style)
        })
        .collect();
    frame.render_widget(List::new(items), chunks[1]);
}

fn render_inline_with_cursor(buf: &TextBuffer, show_cursor: bool) -> Vec<Span<'static>> {
    let text = buf.as_str();
    if !show_cursor {
        return vec![Span::raw(text.to_string())];
    }
    let pos = buf.cursor().min(text.len());
    let before = text[..pos].to_string();
    let rest = &text[pos..];
    let mut chars = rest.chars();
    let cursor_ch = chars
        .next()
        .map(|c| c.to_string())
        .unwrap_or_else(|| " ".to_string());
    let after: String = chars.collect();

    vec![
        Span::raw(before),
        Span::styled(
            cursor_ch,
            Style::default().fg(Color::Black).bg(Color::Yellow),
        ),
        Span::raw(after),
    ]
}

fn render_multiline_with_cursor(buf: &TextBuffer, show_cursor: bool) -> Text<'static> {
    if !show_cursor {
        return Text::from(buf.as_str().to_string());
    }
    let (cur_line, cur_col) = buf.line_col();
    let lines: Vec<Line<'static>> = buf
        .as_str()
        .split('\n')
        .enumerate()
        .map(|(idx, line)| {
            if idx != cur_line {
                return Line::from(line.to_string());
            }
            let chars: Vec<char> = line.chars().collect();
            let col = cur_col.min(chars.len());
            let before: String = chars[..col].iter().collect();
            let cursor_ch = chars
                .get(col)
                .map(|c| c.to_string())
                .unwrap_or_else(|| " ".to_string());
            let after: String = if col < chars.len() {
                chars[col + 1..].iter().collect()
            } else {
                String::new()
            };
            Line::from(vec![
                Span::raw(before),
                Span::styled(
                    cursor_ch,
                    Style::default().fg(Color::Black).bg(Color::Yellow),
                ),
                Span::raw(after),
            ])
        })
        .collect();
    Text::from(lines)
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn pane_border_style(active: bool) -> Style {
    if active {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::Rgb(70, 74, 90))
    }
}

fn pane_title(title: &str, active: bool) -> Line<'static> {
    let style = if active {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Gray)
    };
    Line::from(Span::styled(format!(" {title} "), style))
}

fn method_color(method: HttpMethod) -> Color {
    match method {
        HttpMethod::Get => Color::Green,
        HttpMethod::Post => Color::Blue,
        HttpMethod::Put | HttpMethod::Patch => Color::Yellow,
        HttpMethod::Delete => Color::Red,
        HttpMethod::Head | HttpMethod::Options => Color::Magenta,
    }
}
