use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::theme::Theme;

/// Theme-aware syntax highlighter for pretty-printed JSON lines.
pub fn highlight_json(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| highlight_json_line(line, theme))
        .collect()
}

fn highlight_json_line(line: &str, theme: &Theme) -> Line<'static> {
    if theme.is_no_color {
        return Line::from(Span::raw(line.to_string()));
    }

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
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let is_key = j < chars.len() && chars[j] == ':';
            let style = if is_key {
                Style::default().fg(theme.json_key)
            } else {
                Style::default().fg(theme.json_string)
            };
            spans.push(Span::styled(token, style));
        } else if c.is_ascii_digit()
            || (c == '-' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || matches!(chars[i], '.' | 'e' | 'E' | '+' | '-'))
            {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            spans.push(Span::styled(token, Style::default().fg(theme.json_number)));
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            let style = match token.as_str() {
                "true" | "false" => Style::default().fg(theme.json_bool),
                "null" => Style::default()
                    .fg(theme.json_null)
                    .add_modifier(Modifier::ITALIC),
                _ => theme.text_style(),
            };
            spans.push(Span::styled(token, style));
        } else {
            spans.push(Span::styled(
                c.to_string(),
                Style::default().fg(theme.json_punct),
            ));
            i += 1;
        }
    }

    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    #[test]
    fn distinguishes_json_tokens_and_avoids_dash_word_bug() {
        let theme = Theme::dark();
        let lines = highlight_json(
            "{\n  \"id\": -42,\n  \"ok\": true,\n  \"none\": null\n}",
            &theme,
        );
        assert_eq!(lines.len(), 5);
        // `-foo` outside string should not be colored as number
        let non_num = highlight_json("-foo", &theme);
        assert_eq!(non_num[0].spans[0].style.fg, Some(theme.json_punct));
    }
}
