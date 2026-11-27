use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Table, TableState, Tabs, Wrap,
};
use xmres_core::ApiKeyLocation;

use crate::state::{
    AppState, AuthKind, BodyKind, FocusPane, InputMode, RequestField, RequestTab,
};
use crate::text_edit::TextBuffer;
use crate::theme::Theme;
use crate::views::widgets::{
    display_width, pane_title, render_inline_with_cursor, render_multiline_with_cursor,
    render_resolved_preview, render_scrollbar, style_var_tokens, truncate_display,
};

pub fn draw_request_pane(frame: &mut Frame, area: Rect, state: &mut AppState, theme: &Theme) {
    let active = state.focus == FocusPane::Request;
    let dirty_dot = if state.tab().is_dirty() { " ●" } else { "" };
    let title = format!(
        "[2] Request — {}{dirty_dot}",
        state.tab().current_request.name
    );

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.border_style(active))
        .title(pane_title(&title, active, theme));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // URL bar
            Constraint::Length(1), // resolved URL preview OR subtle divider
            Constraint::Length(1), // sub-tabs
            Constraint::Min(3),    // tab content
        ])
        .split(inner);

    // 1. Flat URL bar: [ METHOD ▾ ] [ URL ... ] [ SEND ]
    let method = state.tab().current_request.method;
    let method_str = format!(" {} ▾ ", method.as_str());
    let is_loading = state.tab().is_loading;
    let send_str = if is_loading { " CANCEL " } else { "  SEND  " };
    let method_w = display_width(&method_str);
    let send_w = display_width(send_str);

    let url_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(method_w),
            Constraint::Min(8),
            Constraint::Length(send_w),
        ])
        .split(chunks[0]);

    state.layout.method_btn = url_cols[0];
    state.layout.url_box = url_cols[1];
    state.layout.send_btn = url_cols[2];

    frame.render_widget(
        Paragraph::new(Span::styled(method_str, theme.method_badge(method))),
        url_cols[0],
    );

    let editing_url = active
        && state.mode == InputMode::Insert
        && state.tab().active_field == RequestField::Url;
    let url_max_cells = url_cols[1].width.saturating_sub(2) as usize;

    let mut url_spans = vec![Span::raw(" ")];
    if state.tab().url_buf.as_str().is_empty() && !editing_url {
        url_spans.push(Span::styled(
            "Enter URL (click or press 'u')...",
            theme.muted_style(),
        ));
    } else if editing_url {
        url_spans.extend(render_inline_with_cursor(
            &state.tab().url_buf,
            true,
            url_max_cells,
            false,
            theme,
        ));
    } else {
        url_spans.extend(style_var_tokens(
            state.tab().url_buf.as_str(),
            state.tab().active_environment(),
            theme,
        ));
    }
    let url_bg = if theme.is_no_color {
        Style::default()
    } else if active && state.tab().active_field == RequestField::Url {
        Style::default().bg(theme.input_active_bg)
    } else {
        Style::default().bg(theme.input_bg)
    };
    frame.render_widget(Paragraph::new(Line::from(url_spans)).style(url_bg), url_cols[1]);

    let send_style = if is_loading {
        theme.danger_badge()
    } else {
        theme.success_badge()
    };
    frame.render_widget(Paragraph::new(Span::styled(send_str, send_style)), url_cols[2]);

    // 2. Resolved URL preview when URL contains `{{...}}`, otherwise subtle divider.
    // (Fixes bug where divider previously overwrote the resolved preview!)
    if state.tab().url_buf.as_str().contains("{{") {
        let preview_spans = render_resolved_preview(
            state.tab().url_buf.as_str(),
            state.tab().active_environment(),
            theme,
        );
        frame.render_widget(Paragraph::new(Line::from(preview_spans)), chunks[1]);
    } else {
        let div = "─".repeat(chunks[1].width as usize);
        frame.render_widget(
            Paragraph::new(Span::styled(div, theme.muted_style())),
            chunks[1],
        );
    }

    // 3. Sub-tabs with counts & exact display-width hit rects
    let mut tab_x = chunks[2].x;
    let mut tab_titles: Vec<Line> = Vec::new();
    let headers_len = state.tab().current_request.headers.len();
    let query_len = state.tab().current_request.query.len();
    let tests_len = state.tab().current_request.tests.len();
    let req_tab = state.tab().request_tab;

    for t in RequestTab::ALL {
        let label = match t {
            RequestTab::Headers if headers_len > 0 => format!(" {} ({headers_len}) ", t.title()),
            RequestTab::Query if query_len > 0 => format!(" {} ({query_len}) ", t.title()),
            RequestTab::Tests if tests_len > 0 => format!(" {} ({tests_len}) ", t.title()),
            _ => format!(" {} ", t.title()),
        };
        let w = display_width(&label);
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
        .position(|t| *t == req_tab)
        .unwrap_or(0);
    let tabs = Tabs::new(tab_titles)
        .select(selected_tab)
        .divider("│")
        .style(theme.muted_style())
        .highlight_style(theme.accent_badge());
    frame.render_widget(tabs, chunks[2]);

    // 4. Structured Tab Content
    state.layout.req_content = chunks[3];
    let content_area = Rect {
        x: chunks[3].x.saturating_add(1),
        y: chunks[3].y.saturating_add(1),
        width: chunks[3].width.saturating_sub(2),
        height: chunks[3].height.saturating_sub(1),
    };

    match req_tab {
        RequestTab::Body => draw_body_tab(frame, content_area, state, active, theme),
        RequestTab::Headers | RequestTab::Query => {
            draw_kv_table_tab(frame, content_area, state, active, theme)
        }
        RequestTab::Auth => draw_auth_tab(frame, content_area, state, active, theme),
        RequestTab::Tests => draw_tests_tab(frame, content_area, state, active, theme),
    }
}

fn draw_body_tab(
    frame: &mut Frame,
    area: Rect,
    state: &mut AppState,
    pane_active: bool,
    theme: &Theme,
) {
    state.layout.body_type_rects.clear();
    if area.height < 2 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(area);

    // Body type pill bar + JSON status indicator
    let body_kind = state.tab().body_kind;
    let mut bar_spans = vec![Span::styled("Type: ", theme.muted_style())];
    let mut cur_x = chunks[0].x.saturating_add(6);

    for kind in BodyKind::ALL {
        let label = format!(" {} ", kind.title());
        let w = display_width(&label);
        state.layout.body_type_rects.push((
            kind,
            Rect {
                x: cur_x,
                y: chunks[0].y,
                width: w,
                height: 1,
            },
        ));
        cur_x = cur_x.saturating_add(w + 1);
        let style = if kind == body_kind {
            theme.warning_badge()
        } else {
            theme.muted_style()
        };
        bar_spans.push(Span::styled(label, style));
        bar_spans.push(Span::raw(" "));
    }

    if body_kind == BodyKind::Json && !state.tab().body_buf.as_str().trim().is_empty() {
        let valid = serde_json::from_str::<serde_json::Value>(state.tab().body_buf.as_str()).is_ok();
        if valid {
            bar_spans.push(Span::styled(
                " ✓ JSON ",
                Style::default().fg(theme.success),
            ));
        } else {
            bar_spans.push(Span::styled(
                " ✗ Invalid JSON ",
                Style::default().fg(theme.danger),
            ));
        }
        bar_spans.push(Span::styled("(Ctrl+F: Format)", theme.muted_style()));
    } else if body_kind == BodyKind::Raw {
        bar_spans.push(Span::styled(
            format!(" Content-Type: {}", state.tab().raw_content_type),
            theme.muted_style(),
        ));
    } else if body_kind == BodyKind::FormUrlEncoded {
        bar_spans.push(Span::styled(" key=value per line", theme.muted_style()));
    } else if body_kind == BodyKind::Multipart {
        bar_spans.push(Span::styled(
            " field=value or file=@path per line",
            theme.muted_style(),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(bar_spans)), chunks[0]);

    let editor_area = Rect {
        y: chunks[1].y.saturating_add(0),
        height: chunks[1].height,
        ..chunks[1]
    };
    state.layout.body_editor_area = editor_area;

    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.tab().active_field == RequestField::TabContent;

    if body_kind == BodyKind::None && state.tab().body_buf.as_str().is_empty() && !editing {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No body. Use Left/Right to pick JSON/Form/Raw, 'b' to edit, or 'e' for $EDITOR.",
                theme.muted_style(),
            )),
            editor_area,
        );
        return;
    }

    // Keep cursor line visible in editor viewport
    let (cur_line, _) = state.tab().body_buf.line_col();
    let total_lines = state.tab().body_buf.as_str().split('\n').count().max(1);
    let view_h = editor_area.height.max(1) as usize;
    let mut scroll = state.tab().body_scroll as usize;
    if editing {
        if cur_line < scroll {
            scroll = cur_line;
        } else if cur_line >= scroll + view_h {
            scroll = cur_line.saturating_sub(view_h - 1);
        }
    }
    let max_scroll = total_lines.saturating_sub(view_h);
    scroll = scroll.min(max_scroll);
    state.tab_mut().body_scroll = scroll.min(u16::MAX as usize) as u16;

    let text: Text<'static> = if state.tab().body_buf.as_str().is_empty() && !editing {
        Text::from(Span::styled(
            "Empty body. Press 'b' or click here to edit, 'e' for $EDITOR.",
            theme.muted_style(),
        ))
    } else {
        render_multiline_with_cursor(&state.tab().body_buf, editing, theme)
    };

    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .scroll((state.tab().body_scroll, 0)),
        editor_area,
    );
    render_scrollbar(frame, editor_area, total_lines, scroll, theme);
}

fn draw_kv_table_tab(
    frame: &mut Frame,
    area: Rect,
    state: &mut AppState,
    pane_active: bool,
    theme: &Theme,
) {
    let items_len = state.tab().active_kv_list().len();
    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.tab().active_field == RequestField::TabContent;

    if items_len == 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No entries yet. Press 'a' to add a row.",
                theme.muted_style(),
            )),
            area,
        );
        return;
    }

    let sel_row = state.tab().kv_state.selected_row.min(items_len - 1);
    state.tab_mut().kv_state.selected_row = sel_row;
    let sel_col = state.tab().kv_state.selected_col;

    // Header takes 1 row; items start at area.y + 1
    state.layout.kv_rows_top_y = area.y.saturating_add(1);

    let key_w = ((u32::from(area.width.saturating_sub(6)) * 38) / 100).max(8) as usize;
    let val_w = area.width.saturating_sub(6).saturating_sub(key_w as u16).max(8) as usize;

    let header = Row::new(vec![
        Cell::from("On").style(theme.muted_style()),
        Cell::from("Key").style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("Value").style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
    ]);

    let rows: Vec<Row> = state
        .tab()
        .active_kv_list()
        .iter()
        .enumerate()
        .map(|(i, kv)| {
            let is_sel = i == sel_row;
            let check = if kv.enabled { "[x]" } else { "[ ]" };

            let key_cell = if is_sel && editing && sel_col == 0 {
                Cell::from(Line::from(render_inline_with_cursor(
                    &state.tab().kv_state.edit_buf,
                    true,
                    key_w,
                    false,
                    theme,
                )))
            } else {
                let style = if is_sel && sel_col == 0 {
                    Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD)
                } else if !kv.enabled {
                    theme.muted_style()
                } else {
                    theme.text_style()
                };
                Cell::from(truncate_display(&kv.key, key_w)).style(style)
            };

            let val_cell = if is_sel && editing && sel_col == 1 {
                Cell::from(Line::from(render_inline_with_cursor(
                    &state.tab().kv_state.edit_buf,
                    true,
                    val_w,
                    false,
                    theme,
                )))
            } else {
                let style = if is_sel && sel_col == 1 {
                    Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD)
                } else if !kv.enabled {
                    theme.muted_style()
                } else {
                    theme.text_style()
                };
                Cell::from(truncate_display(&kv.value, val_w)).style(style)
            };

            let row_style = if is_sel {
                theme.selection_style()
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

    let mut table_state = TableState::default();
    table_state.select(Some(sel_row));
    frame.render_stateful_widget(table, area, &mut table_state);
    state.tab_mut().kv_state.scroll_offset = table_state.offset();

    let body_area = Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    };
    render_scrollbar(frame, body_area, items_len, sel_row, theme);
}

fn draw_auth_tab(
    frame: &mut Frame,
    area: Rect,
    state: &mut AppState,
    pane_active: bool,
    theme: &Theme,
) {
    state.layout.auth_kind_rects.clear();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(area);

    let kind = state.tab().auth_form.kind;
    let mut kind_spans = vec![Span::styled("Type (Left/Right): ", theme.muted_style())];
    let mut cur_x = chunks[0].x.saturating_add(19);
    for k in AuthKind::ALL {
        let label = format!(" {} ", k.title());
        let w = display_width(&label);
        state.layout.auth_kind_rects.push((
            k,
            Rect {
                x: cur_x,
                y: chunks[0].y,
                width: w,
                height: 1,
            },
        ));
        cur_x = cur_x.saturating_add(w + 1);
        let style = if k == kind {
            theme.warning_badge()
        } else {
            theme.muted_style()
        };
        kind_spans.push(Span::styled(label, style));
        kind_spans.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(kind_spans)), chunks[0]);

    state.layout.auth_fields_top_y = chunks[1].y;
    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.tab().active_field == RequestField::TabContent;
    let field_max = chunks[1].width.saturating_sub(16) as usize;
    let reveal = state.tab().auth_reveal_secret;

    let mut lines: Vec<Line> = Vec::new();
    match kind {
        AuthKind::None => {
            lines.push(Line::from(Span::styled(
                "No authentication configured.",
                theme.muted_style(),
            )));
        }
        AuthKind::Bearer => {
            let masked = !reveal && !state.tab().auth_form.token.as_str().contains("{{");
            lines.push(render_form_field(
                "Bearer Token",
                &state.tab().auth_form.token,
                state.tab().auth_form.field_idx == 0,
                editing && state.tab().auth_form.field_idx == 0,
                field_max,
                masked,
                theme,
            ));
            lines.push(Line::from(Span::styled(
                "  Tip: Use {{api_token}} or press Ctrl+R to reveal/hide.",
                theme.muted_style(),
            )));
        }
        AuthKind::Basic => {
            lines.push(render_form_field(
                "Username    ",
                &state.tab().auth_form.username,
                state.tab().auth_form.field_idx == 0,
                editing && state.tab().auth_form.field_idx == 0,
                field_max,
                false,
                theme,
            ));
            let masked = !reveal && !state.tab().auth_form.password.as_str().contains("{{");
            lines.push(render_form_field(
                "Password    ",
                &state.tab().auth_form.password,
                state.tab().auth_form.field_idx == 1,
                editing && state.tab().auth_form.field_idx == 1,
                field_max,
                masked,
                theme,
            ));
            lines.push(Line::from(Span::styled(
                "  Tip: Press Ctrl+R to toggle password visibility.",
                theme.muted_style(),
            )));
        }
        AuthKind::ApiKey => {
            lines.push(render_form_field(
                "Key Name    ",
                &state.tab().auth_form.api_key,
                state.tab().auth_form.field_idx == 0,
                editing && state.tab().auth_form.field_idx == 0,
                field_max,
                false,
                theme,
            ));
            let masked = !reveal && !state.tab().auth_form.api_value.as_str().contains("{{");
            lines.push(render_form_field(
                "Key Value   ",
                &state.tab().auth_form.api_value,
                state.tab().auth_form.field_idx == 1,
                editing && state.tab().auth_form.field_idx == 1,
                field_max,
                masked,
                theme,
            ));
            let loc = match state.tab().auth_form.api_location {
                ApiKeyLocation::Header => "Header",
                ApiKeyLocation::Query => "Query Param",
            };
            lines.push(Line::from(vec![
                Span::styled("Add To      : ", Style::default().fg(theme.accent)),
                Span::styled(format!("{loc} (press 'x' to toggle)"), theme.muted_style()),
            ]));
        }
        AuthKind::OAuth2 => {
            let grant_label = match state.tab().auth_form.oauth_grant {
                xmres_core::OAuth2GrantType::ClientCredentials => "client_credentials",
                xmres_core::OAuth2GrantType::AuthorizationCode => "authorization_code (+PKCE)",
            };
            lines.push(Line::from(vec![
                Span::styled("Grant Type  : ", Style::default().fg(theme.accent)),
                Span::styled(format!("{grant_label} (press 'x' to toggle)"), theme.muted_style()),
            ]));
            lines.push(render_form_field(
                "Token URL   ",
                &state.tab().auth_form.oauth_token_url,
                state.tab().auth_form.field_idx == 0,
                editing && state.tab().auth_form.field_idx == 0,
                field_max,
                false,
                theme,
            ));
            lines.push(render_form_field(
                "Auth URL    ",
                &state.tab().auth_form.oauth_auth_url,
                state.tab().auth_form.field_idx == 1,
                editing && state.tab().auth_form.field_idx == 1,
                field_max,
                false,
                theme,
            ));
            lines.push(render_form_field(
                "Client ID   ",
                &state.tab().auth_form.oauth_client_id,
                state.tab().auth_form.field_idx == 2,
                editing && state.tab().auth_form.field_idx == 2,
                field_max,
                false,
                theme,
            ));
            let masked = !reveal
                && !state
                    .tab()
                    .auth_form
                    .oauth_client_secret
                    .as_str()
                    .contains("{{");
            lines.push(render_form_field(
                "Client Sec. ",
                &state.tab().auth_form.oauth_client_secret,
                state.tab().auth_form.field_idx == 3,
                editing && state.tab().auth_form.field_idx == 3,
                field_max,
                masked,
                theme,
            ));
            lines.push(render_form_field(
                "Scope       ",
                &state.tab().auth_form.oauth_scope,
                state.tab().auth_form.field_idx == 4,
                editing && state.tab().auth_form.field_idx == 4,
                field_max,
                false,
                theme,
            ));
        }
    }

    frame.render_widget(Paragraph::new(lines), chunks[1]);
}

fn render_form_field(
    label: &str,
    buf: &TextBuffer,
    selected: bool,
    editing: bool,
    max_cells: usize,
    masked: bool,
    theme: &Theme,
) -> Line<'static> {
    let mut spans = vec![Span::styled(
        format!("{label}: "),
        Style::default().fg(if selected {
            theme.warning
        } else {
            theme.accent
        }),
    )];
    if buf.as_str().is_empty() && !editing {
        spans.push(Span::styled(
            "(empty - press Enter to edit)",
            theme.muted_style(),
        ));
    } else {
        spans.extend(render_inline_with_cursor(
            buf, editing, max_cells, masked, theme,
        ));
    }
    Line::from(spans)
}

fn draw_tests_tab(
    frame: &mut Frame,
    area: Rect,
    state: &mut AppState,
    pane_active: bool,
    theme: &Theme,
) {
    let editing = pane_active
        && state.mode == InputMode::Insert
        && state.tab().active_field == RequestField::TabContent;

    let tests_len = state.tab().current_request.tests.len();
    state.layout.tests_rows_top_y = area.y;

    if tests_len == 0 && !editing {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No assertions yet. Press 'a' to add (e.g. `status == 200`, `body.items.length > 0`).",
                theme.muted_style(),
            )),
            area,
        );
        return;
    }

    let selected = state.tab().tests_selected.min(tests_len.saturating_sub(1));
    state.tab_mut().tests_selected = selected;
    let max_cells = area.width.saturating_sub(4) as usize;

    let items: Vec<ListItem> = state
        .tab()
        .current_request
        .tests
        .iter()
        .enumerate()
        .map(|(i, expr)| {
            let is_sel = i == selected;
            if is_sel && editing {
                let mut spans = vec![Span::styled("▸ ", Style::default().fg(theme.warning))];
                spans.extend(render_inline_with_cursor(
                    &state.tab().tests_edit_buf,
                    true,
                    max_cells,
                    false,
                    theme,
                ));
                ListItem::new(Line::from(spans))
            } else {
                let style = if is_sel {
                    theme.selection_style()
                } else {
                    theme.text_style()
                };
                ListItem::new(format!("  {expr}")).style(style)
            }
        })
        .collect();

    let mut list_state = ListState::default();
    list_state.select(Some(selected));
    frame.render_stateful_widget(List::new(items), area, &mut list_state);
    render_scrollbar(frame, area, tests_len, selected, theme);
}
