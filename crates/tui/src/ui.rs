use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Tabs, Wrap};
use xmres_core::HttpMethod;

use crate::json_hl::highlight_json;
use crate::state::{
    AppState, FocusPane, InputMode, ModalState, RequestField, RequestTab, ResponseTab,
};
use crate::text_edit::TextBuffer;

pub fn draw(frame: &mut Frame, state: &AppState) {
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(2),
        ])
        .split(frame.area());

    draw_header(frame, root[0], state);

    let main_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(26), Constraint::Percentage(74)])
        .split(root[1]);

    draw_collections(frame, main_cols[0], state);

    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(main_cols[1]);

    draw_request_pane(frame, right_rows[0], state);
    draw_response_pane(frame, right_rows[1], state);
    draw_footer(frame, root[2], state);

    match &state.modal {
        ModalState::None => {}
        ModalState::ProjectPicker { .. } => draw_project_picker(frame, state),
        ModalState::NewRequest { .. } => draw_new_request_modal(frame, state),
        ModalState::RenameRequest { .. } => draw_rename_modal(frame, state),
        ModalState::ConfirmDelete { label, .. } => draw_confirm_delete_modal(frame, label),
        ModalState::Help => draw_help_modal(frame),
    }

    if state.mode == InputMode::CommandPalette {
        draw_command_palette(frame, state);
    }
}

fn draw_header(frame: &mut Frame, area: Rect, state: &AppState) {
    let proj_label = if state.project_loaded {
        state.project.name.as_str()
    } else {
        "(no project)"
    };
    let env_name = state
        .active_environment()
        .map(|e| e.name.as_str())
        .unwrap_or("none");
    let mode_label = match state.mode {
        InputMode::Normal => "NORMAL",
        InputMode::Insert => "INSERT",
        InputMode::CommandPalette => "PALETTE",
    };
    let loading = if state.is_loading {
        " [SENDING... Esc to cancel]"
    } else {
        ""
    };

    let line = Line::from(vec![
        Span::styled(
            format!(" xmres :: {proj_label} "),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" | env: "),
        Span::styled(
            env_name,
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" | mode: "),
        Span::styled(
            mode_label,
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            loading,
            Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
        ),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .title("Workspace (o: Open Project, ?: Help)");
    frame.render_widget(Paragraph::new(line).block(block), area);
}

fn draw_collections(frame: &mut Frame, area: Rect, state: &AppState) {
    let border_style = pane_border_style(state.focus == FocusPane::Collections);
    let entries = state.flattened_entries();

    let items: Vec<ListItem> = if entries.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "(no saved requests - press 'n' or 's')",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let is_sel = i == state.selected_entry_idx;
                let prefix = if is_sel { "> " } else { "  " };
                let line = Line::from(vec![
                    Span::raw(prefix),
                    Span::styled(
                        format!("{:<6} ", e.request.method.as_str()),
                        Style::default()
                            .fg(method_color(e.request.method))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("{}/{}", e.collection_name, e.request.name)),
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

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(border_style)
            .title("[1] Collections (Enter:Load R:Rename d:Del)"),
    );
    frame.render_widget(list, area);
}

fn draw_request_pane(frame: &mut Frame, area: Rect, state: &AppState) {
    let border_style = pane_border_style(state.focus == FocusPane::Request);
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(format!("[2] Request: {}", state.current_request.name));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(2),
            Constraint::Min(3),
        ])
        .split(inner);

    let url_active = state.focus == FocusPane::Request && state.active_field == RequestField::Url;
    let url_style = if url_active {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default()
    };

    let mut url_spans = vec![
        Span::styled(
            format!(" {} ", state.current_request.method.as_str()),
            Style::default()
                .fg(Color::Black)
                .bg(method_color(state.current_request.method))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    let editing_url = state.mode == InputMode::Insert && url_active;
    url_spans.extend(render_inline_with_cursor(&state.url_buf, editing_url));

    frame.render_widget(
        Paragraph::new(Line::from(url_spans)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(url_style)
                .title("URL (m: method, u/i: edit)"),
        ),
        chunks[0],
    );

    let tab_titles: Vec<Line> = RequestTab::ALL
        .iter()
        .map(|t| Line::from(t.title()))
        .collect();
    let selected_tab = RequestTab::ALL
        .iter()
        .position(|t| *t == state.request_tab)
        .unwrap_or(0);
    let tabs = Tabs::new(tab_titles).select(selected_tab).highlight_style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(tabs, chunks[1]);

    let body_active =
        state.focus == FocusPane::Request && state.active_field == RequestField::BodyOrTabText;
    let body_style = if body_active {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default()
    };
    let editing_body = state.mode == InputMode::Insert && body_active;
    let body_text: Text = if state.tab_editor_buf.as_str().is_empty() && !editing_body {
        Text::from(Span::styled(
            "(empty - press 'b' or 'i' to edit inline, 'e' for $EDITOR)",
            Style::default().fg(Color::DarkGray),
        ))
    } else {
        render_multiline_with_cursor(&state.tab_editor_buf, editing_body)
    };
    frame.render_widget(
        Paragraph::new(body_text).wrap(Wrap { trim: false }).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(body_style),
        ),
        chunks[2],
    );
}

fn draw_response_pane(frame: &mut Frame, area: Rect, state: &AppState) {
    let border_style = pane_border_style(state.focus == FocusPane::Response);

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
                    Span::raw("[3] Response "),
                    Span::styled(
                        format!(" {} {} ", resp.status, resp.status_text),
                        Style::default()
                            .fg(Color::Black)
                            .bg(status_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!(
                        " {}ms | {}B | {} ",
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
        None => Line::from("[3] Response (press 'r' to send request)"),
    };

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(title_line);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(inner);

    let tab_titles: Vec<Line> = ResponseTab::ALL
        .iter()
        .map(|t| Line::from(t.title()))
        .collect();
    let selected_tab = ResponseTab::ALL
        .iter()
        .position(|t| *t == state.response_tab)
        .unwrap_or(0);
    let tabs = Tabs::new(tab_titles).select(selected_tab).highlight_style(
        Style::default()
            .fg(Color::Green)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(tabs, chunks[0]);

    let body_widget_text: Text = match state.response_tab {
        ResponseTab::Curl => Text::from(xmres_core::curl::to_curl(&state.current_request)),
        ResponseTab::Body => match &state.last_result {
            None => Text::from(Span::styled(
                "No response yet.",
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
            _ => Text::from("No headers."),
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
            _ => Text::from("No assertions evaluated."),
        },
    };

    frame.render_widget(
        Paragraph::new(body_widget_text)
            .scroll((state.response_scroll, 0))
            .wrap(Wrap { trim: false }),
        chunks[1],
    );
}

fn draw_footer(frame: &mut Frame, area: Rect, state: &AppState) {
    let help = "1-3:Pane | Tab/S-Tab:SubTab | o:Open | r:Send | m:Method | E:Env | i/u/b:Edit | n:New | s:Save | ?:Help | Ctrl+P:Palette | q:Quit";
    let text = format!(" {}\n {}", state.status_message, help);
    frame.render_widget(
        Paragraph::new(text).style(Style::default().fg(Color::Gray)),
        area,
    );
}

fn draw_project_picker(frame: &mut Frame, state: &AppState) {
    let ModalState::ProjectPicker {
        cwd,
        path_input,
        recent,
        selected,
        focus_input,
        error,
        allow_dismiss,
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect(72, 65, frame.area());
    frame.render_widget(Clear, area);

    let title = if *allow_dismiss {
        "Open / Initialize Project (Esc to cancel)"
    } else {
        "Welcome to xmres — Open or Initialize Project"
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
            Constraint::Length(2),
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(3),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!(" Current dir: {}", cwd.display()))
            .style(Style::default().fg(Color::Gray)),
        chunks[0],
    );

    let input_style = if *focus_input {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default()
    };
    let mut input_spans = vec![Span::raw(" ")];
    input_spans.extend(render_inline_with_cursor(path_input, *focus_input));
    frame.render_widget(
        Paragraph::new(Line::from(input_spans)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(input_style)
                .title("Project Path (Tab: toggle list/input, Enter: Open)"),
        ),
        chunks[1],
    );

    let items: Vec<ListItem> = if recent.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  (no recent projects yet — press 'I' to init in current dir)",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        recent
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let is_sel = !*focus_input && i == *selected;
                let style = if is_sel {
                    Style::default().bg(Color::DarkGray).fg(Color::Yellow)
                } else {
                    Style::default()
                };
                ListItem::new(format!("  {}  ({})", p.name, p.path.display())).style(style)
            })
            .collect()
    };
    frame.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title("Recent Projects (Up/Down + Enter)"),
        ),
        chunks[2],
    );

    let footer_msg = if let Some(err) = error {
        Line::from(Span::styled(
            format!(" Error: {err}"),
            Style::default().fg(Color::Red),
        ))
    } else {
        Line::from(
            " Enter: Open selected/path | Ctrl+N: Init new .xmres project in current dir | q: Quit",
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
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect(55, 35, frame.area());
    frame.render_widget(Clear, area);
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title("New Request (Tab: field, Enter: Create, Esc: Cancel)");
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3)])
        .split(inner);

    let name_style = if *active_field == 0 {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default()
    };
    let col_style = if *active_field == 1 {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default()
    };

    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(
            name,
            *active_field == 0,
        )))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(name_style)
                .title("Request Name"),
        ),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(
            collection,
            *active_field == 1,
        )))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(col_style)
                .title("Collection ID"),
        ),
        chunks[1],
    );
}

fn draw_rename_modal(frame: &mut Frame, state: &AppState) {
    let ModalState::RenameRequest { name, .. } = &state.modal else {
        return;
    };
    let area = centered_rect(50, 22, frame.area());
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(name, true))).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title("Rename Request (Enter: Save, Esc: Cancel)"),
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
                .title("Confirm Delete"),
        ),
        area,
    );
}

fn draw_help_modal(frame: &mut Frame) {
    let area = centered_rect(70, 70, frame.area());
    frame.render_widget(Clear, area);
    let lines = vec![
        Line::from(Span::styled(
            " Navigation",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  1 / 2 / 3        Focus [1] Collections, [2] Request, [3] Response"),
        Line::from("  Tab / Shift+Tab  Cycle sub-tabs inside active Request/Response pane"),
        Line::from("  j / k / Up/Down  Move selection (Collections) or scroll (Response)"),
        Line::from("  Enter            Load selected request (when in Collections)"),
        Line::from(""),
        Line::from(Span::styled(
            " Editing & Requests",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  u / b / i        Enter Insert mode (URL / Body / active field)"),
        Line::from("  Arrows/Home/End  Move cursor in Insert mode (Esc to finish)"),
        Line::from("  e                Open Body/Tab in external $EDITOR"),
        Line::from("  m / E            Cycle HTTP method / Cycle Environment"),
        Line::from("  r                Send HTTP request (Esc cancels in-flight)"),
        Line::from("  c                Show generated cURL command"),
        Line::from(""),
        Line::from(Span::styled(
            " Project & Collections",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("  o                Open / Switch / Init Project"),
        Line::from("  n / s / Ctrl+S   New Request modal / Save current Request"),
        Line::from("  R / d            Rename / Delete selected Request"),
        Line::from("  Ctrl+P / ? / q   Command Palette / This Help / Quit"),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title("xmres Keybindings (Esc or ? to close)"),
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
        .title("Command Palette (Esc to close)");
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
        Style::default().fg(Color::DarkGray)
    }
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
