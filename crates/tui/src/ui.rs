use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Tabs, Wrap};
use xmres_core::HttpMethod;

use crate::state::{AppState, FocusPane, InputMode, RequestField, RequestTab, ResponseTab};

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

    if state.mode == InputMode::CommandPalette {
        draw_command_palette(frame, state);
    }
}

fn draw_header(frame: &mut Frame, area: Rect, state: &AppState) {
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
            format!(" xmres :: {} ", state.project.name),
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

    let block = Block::default().borders(Borders::ALL).title("Workspace");
    frame.render_widget(Paragraph::new(line).block(block), area);
}

fn draw_collections(frame: &mut Frame, area: Rect, state: &AppState) {
    let border_style = pane_border_style(state.focus == FocusPane::Collections);
    let entries = state.flattened_entries();

    let items: Vec<ListItem> = if entries.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "(no saved requests - press 's' to save)",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let is_sel = i == state.selected_entry_idx;
                let prefix = if is_sel { "> " } else { "  " };
                let method_color = method_color(e.request.method);
                let line = Line::from(vec![
                    Span::raw(prefix),
                    Span::styled(
                        format!("{:<6} ", e.request.method.as_str()),
                        Style::default()
                            .fg(method_color)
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
            .title("[1] Collections"),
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

    let url_style = if state.focus == FocusPane::Request && state.active_field == RequestField::Url
    {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default()
    };

    let url_line = Line::from(vec![
        Span::styled(
            format!(" {} ", state.current_request.method.as_str()),
            Style::default()
                .fg(Color::Black)
                .bg(method_color(state.current_request.method))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::raw(&state.current_request.url),
    ]);
    frame.render_widget(
        Paragraph::new(url_line).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(url_style)
                .title("URL (m: method, i: edit)"),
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

    let body_style =
        if state.focus == FocusPane::Request && state.active_field == RequestField::BodyOrTabText {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default()
        };
    let placeholder = if state.tab_editor_buf.is_empty() {
        "(empty - press 'i' to edit inline or 'e' for $EDITOR)"
    } else {
        state.tab_editor_buf.as_str()
    };
    frame.render_widget(
        Paragraph::new(placeholder)
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(body_style),
            ),
        chunks[2],
    );
}

fn draw_response_pane(frame: &mut Frame, area: Rect, state: &AppState) {
    let border_style = pane_border_style(state.focus == FocusPane::Response);

    let title = match &state.last_result {
        Some(res) => match &res.response {
            Some(resp) => format!(
                "[3] Response | {} {} | {}ms | {}B | {}",
                resp.status, resp.status_text, resp.duration_ms, resp.size_bytes, resp.protocol
            ),
            None => format!("[3] Response | ERROR | {}ms", res.duration_ms),
        },
        None => "[3] Response (press 'r' to send request)".to_string(),
    };

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(title);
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

    let content = match state.response_tab {
        ResponseTab::Curl => xmres_core::curl::to_curl(&state.current_request),
        ResponseTab::Body => match &state.last_result {
            None => "No response yet.".to_string(),
            Some(res) => {
                if let Some(err) = &res.error {
                    format!("Request Error:\n{err}")
                } else if let Some(resp) = &res.response {
                    resp.pretty_json()
                        .unwrap_or_else(|| resp.body_text().into_owned())
                } else {
                    String::new()
                }
            }
        },
        ResponseTab::Headers => match &state.last_result {
            Some(res) if res.response.is_some() => res
                .response
                .as_ref()
                .unwrap()
                .headers
                .iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => "No headers.".to_string(),
        },
        ResponseTab::Tests => match &state.last_result {
            Some(res) if !res.assertions.is_empty() => res
                .assertions
                .iter()
                .map(|a| {
                    let icon = if a.passed { "PASS" } else { "FAIL" };
                    format!("[{icon}] {} -- {}", a.expression, a.message)
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => "No assertions evaluated.".to_string(),
        },
    };

    frame.render_widget(
        Paragraph::new(content)
            .scroll((state.response_scroll, 0))
            .wrap(Wrap { trim: false }),
        chunks[1],
    );
}

fn draw_footer(frame: &mut Frame, area: Rect, state: &AppState) {
    let help = "1-3:Pane | Tab/S-Tab:SubTab | r:Send | m:Method | E:Env | i:Edit | e:$EDITOR | s:Save | n:New | Ctrl+P:Palette | q:Quit";
    let text = format!(" {}\n {}", state.status_message, help);
    frame.render_widget(
        Paragraph::new(text).style(Style::default().fg(Color::Gray)),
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
