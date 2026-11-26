use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Borders, Scrollbar, ScrollbarOrientation, ScrollbarState,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use xmres_core::Environment;

use crate::text_edit::TextBuffer;
use crate::theme::Theme;

pub fn display_width(s: &str) -> u16 {
    UnicodeWidthStr::width(s) as u16
}

pub fn truncate_display(s: &str, max_cells: usize) -> String {
    if max_cells == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max_cells {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    let budget = max_cells.saturating_sub(1);
    for ch in s.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(1);
        if used + w > budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

pub fn pane_title(title: &str, active: bool, theme: &Theme) -> Line<'static> {
    let style = if active {
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        theme.muted_style()
    };
    Line::from(Span::styled(format!(" {title} "), style))
}

pub fn modal_block(title: impl Into<String>, border_style: Style) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(border_style)
        .title(title.into())
}

pub fn render_scrollbar(frame: &mut Frame, area: Rect, total: usize, position: usize, theme: &Theme) {
    if area.height == 0 || area.width == 0 || total <= area.height as usize {
        return;
    }
    let mut sb_state = ScrollbarState::new(total).position(position.min(total.saturating_sub(1)));
    let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some("│"))
        .thumb_symbol("█")
        .track_style(theme.muted_style())
        .thumb_style(Style::default().fg(theme.accent));
    frame.render_stateful_widget(sb, area, &mut sb_state);
}

pub fn render_inline_with_cursor(
    buf: &TextBuffer,
    show_cursor: bool,
    max_cells: usize,
    masked: bool,
    theme: &Theme,
) -> Vec<Span<'static>> {
    if !show_cursor {
        let raw = if masked {
            "•".repeat(buf.as_str().chars().count())
        } else {
            buf.as_str().to_string()
        };
        let clipped = if max_cells > 0 {
            truncate_display(&raw, max_cells)
        } else {
            raw
        };
        return vec![Span::styled(clipped, theme.text_style())];
    }

    let (before, cursor_ch, after) = buf.visible_single_line(max_cells.max(6), masked);
    vec![
        Span::styled(before, theme.text_style()),
        Span::styled(cursor_ch, theme.cursor_style()),
        Span::styled(after, theme.text_style()),
    ]
}

pub fn render_multiline_with_cursor(
    buf: &TextBuffer,
    show_cursor: bool,
    theme: &Theme,
) -> Text<'static> {
    if !show_cursor {
        let lines: Vec<Line<'static>> = buf
            .as_str()
            .split('\n')
            .map(|l| Line::from(Span::styled(l.to_string(), theme.text_style())))
            .collect();
        return Text::from(lines);
    }

    let (cur_line, cur_col) = buf.line_col();
    let lines: Vec<Line<'static>> = buf
        .as_str()
        .split('\n')
        .enumerate()
        .map(|(idx, line)| {
            if idx != cur_line {
                return Line::from(Span::styled(line.to_string(), theme.text_style()));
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
                Span::styled(before, theme.text_style()),
                Span::styled(cursor_ch, theme.cursor_style()),
                Span::styled(after, theme.text_style()),
            ])
        })
        .collect();
    Text::from(lines)
}

pub fn centered_rect_clamped(
    percent_x: u16,
    percent_y: u16,
    min_w: u16,
    min_h: u16,
    r: Rect,
) -> Rect {
    let target_w = ((u32::from(r.width) * u32::from(percent_x)) / 100) as u16;
    let target_h = ((u32::from(r.height) * u32::from(percent_y)) / 100) as u16;

    let w = target_w.max(min_w).min(r.width.saturating_sub(2).max(1));
    let h = target_h.max(min_h).min(r.height.saturating_sub(2).max(1));

    let x = r.x + r.width.saturating_sub(w) / 2;
    let y = r.y + r.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

pub fn split_vertical_2(area: Rect, top_pct: u16) -> [Rect; 2] {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(top_pct),
            Constraint::Percentage(100u16.saturating_sub(top_pct)),
        ])
        .split(area);
    [chunks[0], chunks[1]]
}

pub fn lookup_env_token<'a>(
    raw_name: &str,
    env: Option<&'a Environment>,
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

pub fn style_var_tokens(
    input: &str,
    env: Option<&Environment>,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        if start > 0 {
            spans.push(Span::styled(rest[..start].to_string(), theme.text_style()));
        }
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let token = &rest[start..start + 2 + end + 2];
            let name = after[..end].trim();
            let fg = match lookup_env_token(name, env) {
                Some(Ok(_)) => theme.success,
                Some(Err(())) => theme.warning,
                None => theme.danger,
            };
            let style = if theme.is_no_color {
                Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default().fg(fg).add_modifier(Modifier::BOLD)
            };
            spans.push(Span::styled(token.to_string(), style));
            rest = &after[end + 2..];
        } else {
            spans.push(Span::styled(rest[start..].to_string(), theme.text_style()));
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        spans.push(Span::styled(rest.to_string(), theme.text_style()));
    }
    spans
}

pub fn render_resolved_preview(
    input: &str,
    env: Option<&Environment>,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let mut spans = vec![Span::styled(" ↳ ", theme.muted_style())];
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        if start > 0 {
            spans.push(Span::styled(rest[..start].to_string(), theme.muted_style()));
        }
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let token = &rest[start..start + 2 + end + 2];
            let name = after[..end].trim();
            match lookup_env_token(name, env) {
                Some(Ok(val)) => spans.push(Span::styled(
                    val.to_string(),
                    Style::default().fg(theme.success),
                )),
                Some(Err(())) => spans.push(Span::styled(
                    "••••".to_string(),
                    Style::default().fg(theme.warning),
                )),
                None => spans.push(Span::styled(
                    token.to_string(),
                    Style::default().fg(theme.danger),
                )),
            }
            rest = &after[end + 2..];
        } else {
            spans.push(Span::styled(rest[start..].to_string(), theme.muted_style()));
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        spans.push(Span::styled(rest.to_string(), theme.muted_style()));
    }
    spans
}
