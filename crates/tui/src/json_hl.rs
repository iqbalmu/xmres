use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// Lightweight syntax highlighter for pretty-printed JSON lines.
pub fn highlight_json(text: &str) -> Vec<Line<'static>> {
    text.lines().map(highlight_json_line).collect()
}

fn highlight_json_line(line: &str) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            let start = i;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            spans.push(Span::raw(s));
        } else if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 2;
                } else if chars[i] == '"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            let token: String = chars[start..i].iter().collect();
            // Check if followed by ':' (ignoring whitespace) -> JSON key
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let is_key = j < chars.len() && chars[j] == ':';
            let color = if is_key { Color::Cyan } else { Color::Green };
            spans.push(Span::styled(token, Style::default().fg(color)));
        } else if c == '-' || c.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '.' | '+' | '-'))
            {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            spans.push(Span::styled(token, Style::default().fg(Color::Yellow)));
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            let style = match token.as_str() {
                "true" | "false" | "null" => Style::default().fg(Color::Magenta),
                _ => Style::default(),
            };
            spans.push(Span::styled(token, style));
        } else {
            spans.push(Span::styled(
                c.to_string(),
                Style::default().fg(Color::DarkGray),
            ));
            i += 1;
        }
    }

    Line::from(spans)
}
