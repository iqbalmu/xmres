use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Paragraph, Tabs, Wrap};
use xmres_core::{curl, format_bytes};
use xmres_secrets::mask_secrets;

use crate::json_hl::{highlight_json, render_collapsible_json};
use crate::state::{
    AppState, CachedResponseView, FocusPane, ResponseCacheKey, ResponseTab, WorkspaceTab,
};
use crate::theme::Theme;
use crate::views::widgets::{
    display_width, pane_title, render_inline_with_cursor, render_scrollbar,
};

const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn draw_response_pane(frame: &mut Frame, area: Rect, state: &mut AppState, theme: &Theme) {
    let active = state.focus == FocusPane::Response;
    let is_loading = state.tab().is_loading;

    let title_line = if is_loading {
        let spin = SPINNER_FRAMES[state.spinner_tick % SPINNER_FRAMES.len()];
        let elapsed = state
            .tab()
            .loading_started
            .map(|s| format!("{:.1}s", s.elapsed().as_secs_f32()))
            .unwrap_or_else(|| "0.0s".to_string());
        Line::from(vec![
            Span::styled(
                " [3] Response ",
                if active {
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    theme.muted_style()
                },
            ),
            Span::styled(format!(" {spin} SENDING {elapsed} "), theme.warning_badge()),
            Span::raw(" "),
        ])
    } else {
        match &state.tab().last_result {
            Some(res) => match &res.response {
                Some(resp) => {
                    let ttfb = resp
                        .ttfb_ms
                        .map(|t| format!("TTFB {t}ms • "))
                        .unwrap_or_default();
                    let mut spans = vec![
                        Span::styled(
                            " [3] Response ",
                            if active {
                                Style::default()
                                    .fg(theme.accent)
                                    .add_modifier(Modifier::BOLD)
                            } else {
                                theme.muted_style()
                            },
                        ),
                        Span::styled(
                            format!(" {} {} ", resp.status, resp.status_text),
                            theme.status_badge(resp.status),
                        ),
                        Span::styled(
                            format!(
                                " {}{}ms • {} • {} ",
                                ttfb,
                                resp.duration_ms,
                                format_bytes(resp.size_bytes),
                                resp.protocol
                            ),
                            theme.muted_style(),
                        ),
                    ];
                    if resp.truncated {
                        spans.push(Span::styled(" [TRUNCATED] ", theme.warning_badge()));
                    }
                    Line::from(spans)
                }
                None => Line::from(vec![
                    Span::styled(" [3] Response ", theme.muted_style()),
                    Span::styled(" ERROR ", theme.danger_badge()),
                    Span::styled(format!(" {}ms ", res.duration_ms), theme.muted_style()),
                ]),
            },
            None => pane_title("[3] Response", active, theme),
        }
    };

    let title_width = title_line.width() as u16;
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.border_style(active))
        .title(title_line);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3)])
        .split(inner);

    // Sub-tabs + Copy button on right
    let copy_label = " [y] Copy ";
    let copy_w = display_width(copy_label);
    let tab_bar_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(copy_w)])
        .split(chunks[0]);

    let assertions_badge = state.tab().last_result.as_ref().and_then(|res| {
        if res.assertions.is_empty() {
            None
        } else {
            let passed = res.assertions.iter().filter(|a| a.passed).count();
            let total = res.assertions.len();
            let mark = if passed == total { "✓" } else { "✗" };
            Some(format!("{mark}{passed}/{total}"))
        }
    });

    let mut tab_x = tab_bar_cols[0].x;
    let mut tab_titles: Vec<Line> = Vec::new();
    for t in ResponseTab::ALL {
        let label = match (t, &assertions_badge) {
            (ResponseTab::Tests, Some(b)) => format!(" {} ({b}) ", t.title()),
            _ => format!(" {} ", t.title()),
        };
        let w = display_width(&label);
        state.layout.resp_tab_rects.push((
            t,
            Rect {
                x: tab_x,
                y: tab_bar_cols[0].y,
                width: w,
                height: 1,
            },
        ));
        tab_x = tab_x.saturating_add(w + 1);
        tab_titles.push(Line::from(label));
    }

    let selected_tab = ResponseTab::ALL
        .iter()
        .position(|t| *t == state.tab().response_tab)
        .unwrap_or(0);
    let tabs = Tabs::new(tab_titles)
        .select(selected_tab)
        .divider("│")
        .style(theme.muted_style())
        .highlight_style(theme.success_badge());
    frame.render_widget(tabs, tab_bar_cols[0]);

    state.layout.copy_btn = tab_bar_cols[1];
    frame.render_widget(
        Paragraph::new(Span::styled(copy_label, theme.surface_style())),
        tab_bar_cols[1],
    );

    let content_area = Rect {
        x: chunks[1].x.saturating_add(1),
        y: chunks[1].y.saturating_add(1),
        width: chunks[1].width.saturating_sub(2),
        height: chunks[1].height.saturating_sub(1),
    };

    if is_loading {
        let spin = SPINNER_FRAMES[state.spinner_tick % SPINNER_FRAMES.len()];
        let elapsed = state
            .tab()
            .loading_started
            .map(|s| format!("{:.1}s", s.elapsed().as_secs_f32()))
            .unwrap_or_else(|| "0.0s".to_string());
        let loading_lines = vec![
            Line::from(""),
            Line::from(vec![
                Span::styled(
                    format!("  {spin} Waiting for response... "),
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(elapsed, Style::default().fg(theme.warning)),
            ]),
            Line::from(Span::styled(
                "    Press Esc or click CANCEL to abort.",
                theme.muted_style(),
            )),
        ];
        frame.render_widget(Paragraph::new(loading_lines), content_area);
        return;
    }

    // Build or reuse cached formatted + highlighted + search-highlighted view.
    ensure_response_cache(state.tab_mut(), theme);

    let (total_lines, total_matches, display_text) = {
        let cache = state
            .tab()
            .response_cache
            .as_ref()
            .expect("cache populated");
        (
            cache.styled_lines.len().max(1),
            cache.match_lines.len(),
            Text::from(cache.styled_lines.clone()),
        )
    };

    // Clamp scroll to document length so user cannot scroll infinitely into blank space.
    let show_search_bar =
        state.tab().response_search_active || !state.tab().response_search_query.is_empty();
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

    let max_scroll = total_lines.saturating_sub(body_rect.height.max(1) as usize);
    let clamped_scroll = (state.tab().response_scroll as usize).min(max_scroll);
    state.tab_mut().response_scroll = clamped_scroll.min(u16::MAX as usize) as u16;

    let cur_line = (clamped_scroll + 1).min(total_lines);
    let mut status_badges = vec![Span::styled(
        format!(" L{cur_line}/{total_lines} "),
        theme.muted_style(),
    )];
    if !state.tab().response_wrap {
        status_badges.push(Span::styled(
            " [NOWRAP] ",
            Style::default().fg(theme.warning),
        ));
    }
    if state.zoomed_pane == Some(FocusPane::Response) {
        status_badges.push(Span::styled(" [ZOOM] ", theme.accent_badge()));
    }

    // Render top-right badges only if they won't collide with the response title!
    let badge_line = Line::from(status_badges);
    let badge_w = badge_line.width() as u16;
    if area.width > title_width.saturating_add(badge_w).saturating_add(3) {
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

    let hscroll = if state.tab().response_wrap {
        0
    } else {
        state.tab().response_hscroll
    };
    let mut para = Paragraph::new(display_text).scroll((state.tab().response_scroll, hscroll));
    if state.tab().response_wrap {
        para = para.wrap(Wrap { trim: false });
    }
    frame.render_widget(para, body_rect);
    render_scrollbar(frame, body_rect, total_lines, clamped_scroll, theme);

    if let Some(s_rect) = search_rect {
        let mut spans = vec![Span::styled(" / ", theme.warning_badge()), Span::raw(" ")];
        let query_max = s_rect.width.saturating_sub(36).max(8) as usize;
        if state.tab().response_search_active {
            spans.extend(render_inline_with_cursor(
                &state.tab().response_search_buf,
                true,
                query_max,
                false,
                theme,
            ));
        } else {
            spans.push(Span::styled(
                state.tab().response_search_query.clone(),
                Style::default().fg(theme.warning),
            ));
        }
        let match_info = if total_matches > 0 {
            let cur = (state.tab().response_search_match_idx % total_matches) + 1;
            format!("  [{cur}/{total_matches}]  (n/N: Next/Prev, Esc: Clear)")
        } else if !state.tab().response_search_query.is_empty() {
            "  [0 matches]  (Esc: Clear)".to_string()
        } else {
            "  (Enter: Find, Esc: Cancel)".to_string()
        };
        spans.push(Span::styled(match_info, theme.muted_style()));
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(theme.surface_style()),
            s_rect,
        );
    }
}

/// Ensures `tab.response_cache` matches the current tab state, rebuilding only when inputs change.
pub fn ensure_response_cache(tab: &mut WorkspaceTab, theme: &Theme) {
    let curl_fp = if tab.response_tab == ResponseTab::Curl {
        tab.curl_fingerprint()
    } else {
        0
    };
    let fold_fp = if tab.response_tab == ResponseTab::Body {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        tab.response_collapsed_paths.len().hash(&mut h);
        for p in &tab.response_collapsed_paths {
            p.hash(&mut h);
        }
        h.finish()
    } else {
        0
    };
    let key = ResponseCacheKey {
        result_id: tab.last_result.as_ref().map(|r| r.id),
        response_tab: tab.response_tab,
        theme_kind: theme.kind,
        search_query: tab.response_search_query.clone(),
        curl_fingerprint: curl_fp,
        fold_fingerprint: fold_fp,
    };

    if tab
        .response_cache
        .as_ref()
        .is_some_and(|c| c.key == key)
    {
        return;
    }

    let secret_refs: Vec<&str> = tab.last_secrets.iter().map(String::as_str).collect();
    let (plain_text, base_lines, line_paths) = build_base_response_content(tab, &secret_refs, theme);

    let (styled_lines, match_lines) = if !key.search_query.is_empty() {
        highlight_search_safe(base_lines, &key.search_query, theme)
    } else {
        (base_lines, Vec::new())
    };

    tab.response_cache = Some(CachedResponseView {
        key,
        plain_text,
        styled_lines,
        match_lines,
        line_paths,
    });
}

/// Returns `(plain_text, extension)` for clipboard copy or `$EDITOR` without re-parsing JSON when cached.
pub fn response_plain_text_cached(tab: &mut WorkspaceTab, theme: &Theme) -> (String, &'static str) {
    ensure_response_cache(tab, theme);
    let txt = tab
        .response_cache
        .as_ref()
        .map(|c| c.plain_text.clone())
        .unwrap_or_default();
    let ext = match tab.response_tab {
        ResponseTab::Curl => "sh",
        ResponseTab::Body => {
            if tab
                .last_result
                .as_ref()
                .and_then(|r| r.response.as_ref())
                .and_then(|r| r.header("content-type"))
                .is_some_and(|ct| ct.contains("json"))
            {
                "json"
            } else {
                "txt"
            }
        }
        ResponseTab::Headers | ResponseTab::Timing | ResponseTab::Tests => "txt",
    };
    (txt, ext)
}

fn build_base_response_content(
    tab: &WorkspaceTab,
    secret_refs: &[&str],
    theme: &Theme,
) -> (String, Vec<Line<'static>>, Vec<String>) {
    let (plain, lines) = match tab.response_tab {
        ResponseTab::Curl => {
            let cmd = curl::to_curl_redacted(&tab.current_request, |s| {
                mask_secrets(s, secret_refs)
            });
            let lines = cmd
                .lines()
                .map(|l| Line::from(Span::styled(l.to_string(), theme.text_style())))
                .collect();
            (cmd, lines)
        }
        ResponseTab::Body => match &tab.last_result {
            None => (
                String::new(),
                vec![Line::from(Span::styled(
                    "No response yet. Press 'r' or click SEND.",
                    theme.muted_style(),
                ))],
            ),
            Some(res) => {
                if let Some(err) = &res.error {
                    let msg = format!("Request Error:\n{err}\n\nTips:\n  • Press 'r' to retry\n  • Press 'E' to check environment variables & secrets");
                    let lines = msg
                        .lines()
                        .enumerate()
                        .map(|(i, l)| {
                            let style = if i <= 1 {
                                Style::default().fg(theme.danger)
                            } else {
                                theme.muted_style()
                            };
                            Line::from(Span::styled(l.to_string(), style))
                        })
                        .collect();
                    (err.clone(), lines)
                } else if let Some(resp) = &res.response {
                    if let Ok(json_val) = serde_json::from_slice::<serde_json::Value>(&resp.body) {
                        return render_collapsible_json(
                            &json_val,
                            &tab.response_collapsed_paths,
                            theme,
                        );
                    } else if let Some(pretty) = resp.pretty_json() {
                        let lines = highlight_json(&pretty, theme);
                        (pretty, lines)
                    } else {
                        let raw = resp.body_text().into_owned();
                        let lines = raw
                            .lines()
                            .map(|l| Line::from(Span::styled(l.to_string(), theme.text_style())))
                            .collect();
                        (raw, lines)
                    }
                } else {
                    (String::new(), Vec::new())
                }
            }
        },
        ResponseTab::Headers => match &tab.last_result {
            Some(res) if res.response.is_some() => {
                let hdrs = &res.response.as_ref().unwrap().headers;
                let plain = hdrs
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let lines = hdrs
                    .iter()
                    .map(|(k, v)| {
                        Line::from(vec![
                            Span::styled(format!("{k}: "), Style::default().fg(theme.accent)),
                            Span::styled(v.clone(), theme.text_style()),
                        ])
                    })
                    .collect();
                (plain, lines)
            }
            _ => (
                String::new(),
                vec![Line::from(Span::styled(
                    "No headers.",
                    theme.muted_style(),
                ))],
            ),
        },
        ResponseTab::Timing => match &tab.last_result {
            Some(res) if res.response.is_some() => {
                let resp = res.response.as_ref().unwrap();
                let total = resp.duration_ms.max(1);
                let timing = resp.timing.clone().unwrap_or_else(|| xmres_core::TimingBreakdown {
                    dns_ms: None,
                    connect_ms: None,
                    tls_ms: None,
                    ttfb_ms: resp.ttfb_ms,
                    download_ms: resp.ttfb_ms.map(|t| resp.duration_ms.saturating_sub(t)),
                    total_ms: resp.duration_ms,
                });
                let phases: [(&str, Option<u64>); 5] = [
                    ("DNS Lookup", timing.dns_ms),
                    ("TCP Connect", timing.connect_ms),
                    ("TLS Handshake", timing.tls_ms),
                    ("TTFB (Wait)", timing.ttfb_ms),
                    ("Download", timing.download_ms),
                ];
                let mut plain_lines = Vec::new();
                let mut lines = Vec::new();
                for (label, val) in phases {
                    let val_str = val
                        .map(|ms| format!("{ms:>5} ms"))
                        .unwrap_or_else(|| "    N/A ".to_string());
                    let bar_len = val
                        .map(|ms| ((ms as f64 / total as f64) * 24.0).round() as usize)
                        .unwrap_or(0)
                        .clamp(usize::from(val.is_some()), 24);
                    let bar = if val.is_some() {
                        format!("{}{}", "█".repeat(bar_len), "░".repeat(24 - bar_len))
                    } else {
                        "░".repeat(24)
                    };
                    plain_lines.push(format!("{label:<14} {val_str}  {bar}"));
                    lines.push(Line::from(vec![
                        Span::styled(format!("{label:<14} "), Style::default().fg(theme.accent)),
                        Span::styled(format!("{val_str}  "), theme.text_style()),
                        Span::styled(
                            bar,
                            if val.is_some() {
                                Style::default().fg(theme.success)
                            } else {
                                theme.muted_style()
                            },
                        ),
                    ]));
                }
                plain_lines.push("─".repeat(48));
                plain_lines.push(format!("{:<14} {:>5} ms", "Total", timing.total_ms));
                lines.push(Line::from(Span::styled("─".repeat(48), theme.muted_style())));
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{:<14} ", "Total"),
                        Style::default()
                            .fg(theme.accent)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("{:>5} ms", timing.total_ms),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                ]));
                (plain_lines.join("\n"), lines)
            }
            _ => (
                String::new(),
                vec![Line::from(Span::styled(
                    "No timing data yet.",
                    theme.muted_style(),
                ))],
            ),
        },
        ResponseTab::Tests => match &tab.last_result {
            Some(res) if !res.assertions.is_empty() => {
                let plain = res
                    .assertions
                    .iter()
                    .map(|a| {
                        let tag = if a.passed { "✓ PASS" } else { "✗ FAIL" };
                        format!("[{tag}] {} -- {}", a.expression, a.message)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let lines = res
                    .assertions
                    .iter()
                    .map(|a| {
                        let (mark, fg) = if a.passed {
                            ("✓ PASS ", theme.success)
                        } else {
                            ("✗ FAIL ", theme.danger)
                        };
                        Line::from(vec![
                            Span::styled(
                                mark,
                                Style::default().fg(fg).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(a.expression.clone(), theme.text_style()),
                            Span::styled(format!("  —  {}", a.message), theme.muted_style()),
                        ])
                    })
                    .collect();
                (plain, lines)
            }
            _ => (
                String::new(),
                vec![Line::from(Span::styled(
                    "No assertions evaluated. Add assertions in Request -> Tests tab.",
                    theme.muted_style(),
                ))],
            ),
        },
    };
    (plain, lines, Vec::new())
}

/// Unicode-safe case-insensitive search highlighting across full line text
/// (never panics on multi-byte lowercase expansions like `İ`, and matches across token boundaries).
pub fn highlight_search_safe(
    lines: Vec<Line<'static>>,
    query: &str,
    theme: &Theme,
) -> (Vec<Line<'static>>, Vec<usize>) {
    let q_chars: Vec<char> = query.to_lowercase().chars().collect();
    if q_chars.is_empty() {
        return (lines, Vec::new());
    }

    let match_style = theme.search_match_style();
    let mut match_lines = Vec::new();
    let mut out_lines = Vec::with_capacity(lines.len());

    for (line_idx, line) in lines.into_iter().enumerate() {
        // Flatten styled chars so cross-span queries like `"id": 42` match reliably.
        let mut flat: Vec<(char, Style)> = Vec::new();
        for span in line.spans {
            for ch in span.content.chars() {
                flat.push((ch, span.style));
            }
        }
        if flat.is_empty() {
            out_lines.push(Line::default());
            continue;
        }

        // Build lowercase char stream + mapping back to original `flat` char index.
        let mut lower_chars: Vec<char> = Vec::with_capacity(flat.len());
        let mut orig_idx_map: Vec<usize> = Vec::with_capacity(flat.len());
        for (orig_i, (ch, _)) in flat.iter().enumerate() {
            for lc in ch.to_lowercase() {
                lower_chars.push(lc);
                orig_idx_map.push(orig_i);
            }
        }

        let mut highlighted = vec![false; flat.len()];
        let q_len = q_chars.len();
        let mut i = 0usize;
        while i + q_len <= lower_chars.len() {
            if lower_chars[i..i + q_len] == q_chars[..] {
                let start_orig = orig_idx_map[i];
                let end_orig = orig_idx_map[i + q_len - 1];
                for flag in &mut highlighted[start_orig..=end_orig] {
                    *flag = true;
                }
                match_lines.push(line_idx);
                i += q_len;
            } else {
                i += 1;
            }
        }

        // Re-group contiguous chars with identical final style.
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut cur_text = String::new();
        let mut cur_style: Option<Style> = None;

        for (idx, (ch, base_style)) in flat.into_iter().enumerate() {
            let final_style = if highlighted[idx] {
                match_style
            } else {
                base_style
            };
            if cur_style == Some(final_style) {
                cur_text.push(ch);
            } else {
                if let Some(st) = cur_style.take() {
                    spans.push(Span::styled(std::mem::take(&mut cur_text), st));
                }
                cur_text.push(ch);
                cur_style = Some(final_style);
            }
        }
        if let Some(st) = cur_style {
            spans.push(Span::styled(cur_text, st));
        }

        out_lines.push(Line::from(spans));
    }

    (out_lines, match_lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_search_handles_unicode_case_expansion_without_panic() {
        let theme = Theme::dark();
        // Turkish capital I with dot above (`İ`) lowercases to 2 chars (`i` + combining dot).
        let lines = vec![Line::from(vec![
            Span::raw("İstanbul "),
            Span::raw("match_me"),
        ])];
        let (out, matches) = highlight_search_safe(lines, "match_me", &theme);
        assert_eq!(out.len(), 1);
        assert_eq!(matches, vec![0]);
    }
}
