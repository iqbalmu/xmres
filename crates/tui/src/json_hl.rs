use std::collections::BTreeSet;

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::theme::Theme;

/// Theme-aware syntax highlighter for pretty-printed JSON lines.
pub fn highlight_json(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| highlight_json_line(line, theme))
        .collect()
}

/// Renders pretty JSON with collapsible containers (`Object` / `Array`) and parallel JSONPath per line.
pub fn render_collapsible_json(
    value: &Value,
    collapsed_paths: &BTreeSet<String>,
    theme: &Theme,
) -> (String, Vec<Line<'static>>, Vec<String>) {
    let mut raw_lines: Vec<String> = Vec::new();
    let mut line_paths: Vec<String> = Vec::new();
    format_json_node(
        value,
        "$",
        0,
        None,
        false,
        collapsed_paths,
        &mut raw_lines,
        &mut line_paths,
    );
    let plain = raw_lines.join("\n");
    let styled = raw_lines
        .iter()
        .map(|l| highlight_json_line(l, theme))
        .collect();
    (plain, styled, line_paths)
}

#[allow(clippy::too_many_arguments)]
fn format_json_node(
    value: &Value,
    path: &str,
    indent: usize,
    key_prefix: Option<&str>,
    trailing_comma: bool,
    collapsed: &BTreeSet<String>,
    out_lines: &mut Vec<String>,
    out_paths: &mut Vec<String>,
) {
    let pad = "  ".repeat(indent);
    let prefix = match key_prefix {
        Some(k) => format!("{pad}{}: ", serde_json::to_string(k).unwrap_or_default()),
        None => pad.clone(),
    };
    let comma = if trailing_comma { "," } else { "" };

    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out_lines.push(format!("{prefix}{{}}{comma}"));
                out_paths.push(path.to_string());
                return;
            }
            if collapsed.contains(path) {
                out_lines.push(format!("{prefix}{{ ... {} keys }}{comma}", map.len()));
                out_paths.push(path.to_string());
                return;
            }
            out_lines.push(format!("{prefix}{{"));
            out_paths.push(path.to_string());
            let len = map.len();
            for (idx, (k, v)) in map.iter().enumerate() {
                let child_path = format!("{path}.{k}");
                format_json_node(
                    v,
                    &child_path,
                    indent + 1,
                    Some(k),
                    idx + 1 < len,
                    collapsed,
                    out_lines,
                    out_paths,
                );
            }
            out_lines.push(format!("{pad}}}{comma}"));
            out_paths.push(path.to_string());
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                out_lines.push(format!("{prefix}[]{comma}"));
                out_paths.push(path.to_string());
                return;
            }
            if collapsed.contains(path) {
                out_lines.push(format!("{prefix}[ ... {} items ]{comma}", arr.len()));
                out_paths.push(path.to_string());
                return;
            }
            out_lines.push(format!("{prefix}["));
            out_paths.push(path.to_string());
            let len = arr.len();
            for (idx, v) in arr.iter().enumerate() {
                let child_path = format!("{path}[{idx}]");
                format_json_node(
                    v,
                    &child_path,
                    indent + 1,
                    None,
                    idx + 1 < len,
                    collapsed,
                    out_lines,
                    out_paths,
                );
            }
            out_lines.push(format!("{pad}]{comma}"));
            out_paths.push(path.to_string());
        }
        scalar => {
            let val_str = serde_json::to_string(scalar).unwrap_or_else(|_| "null".to_string());
            out_lines.push(format!("{prefix}{val_str}{comma}"));
            out_paths.push(path.to_string());
        }
    }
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

    #[test]
    fn renders_collapsible_json_with_paths() {
        let theme = Theme::dark();
        let val = serde_json::json!({
            "data": [
                {"id": 1, "name": "ada"},
                {"id": 2, "name": "grace"}
            ]
        });
        let mut collapsed = BTreeSet::new();
        let (plain_open, _, paths_open) = render_collapsible_json(&val, &collapsed, &theme);
        assert!(paths_open.iter().any(|p| p == "$.data[0].id"));
        assert!(plain_open.contains("\"ada\""));

        collapsed.insert("$.data".to_string());
        let (plain_closed, _, paths_closed) = render_collapsible_json(&val, &collapsed, &theme);
        assert!(plain_closed.contains("[ ... 2 items ]"));
        assert!(!plain_closed.contains("\"ada\""));
        assert!(paths_closed.iter().any(|p| p == "$.data"));
    }
}
