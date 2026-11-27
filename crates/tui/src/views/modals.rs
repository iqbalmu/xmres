use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, List, ListItem, ListState, Paragraph, Wrap};
use xmres_core::{SecretSource, format_bytes};

use crate::state::{
    AppState, EnvManagerFocus, EnvManagerSubModal, ModalState, PickerView, RequestField,
    sorted_env_entries,
};
use crate::theme::Theme;
use crate::views::widgets::{
    centered_rect_clamped, modal_block, render_inline_with_cursor, render_scrollbar,
    truncate_display,
};

pub fn draw_modals(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    state.layout.modal_outer = Rect::default();
    state.layout.modal_input = Rect::default();
    state.layout.modal_left = Rect::default();
    state.layout.modal_right = Rect::default();

    match state.modal.clone() {
        ModalState::None => {}
        ModalState::EnvManager { .. } => draw_env_manager_modal(frame, state, theme),
        ModalState::ProjectPicker { .. } => draw_project_picker(frame, state, theme),
        ModalState::NewRequest { .. } => draw_new_request_modal(frame, state, theme),
        ModalState::RenameRequest { .. } => draw_rename_modal(frame, state, theme),
        ModalState::ConfirmDelete { label, .. } => draw_confirm_delete_modal(frame, &label, theme),
        ModalState::ConfirmUnsaved { request_name, .. } => {
            draw_confirm_unsaved_modal(frame, &request_name, theme)
        }
        ModalState::History { .. } => draw_history_modal(frame, state, theme),
        ModalState::ApiDiff { .. } => draw_api_diff_modal(frame, state, theme),
        ModalState::OpenApiExplorer { .. } => draw_openapi_explorer_modal(frame, state, theme),
        ModalState::ResponseCompare { .. } => draw_response_compare_modal(frame, state, theme),
        ModalState::Help { scroll } => draw_help_modal(frame, scroll, theme),
    }
}

fn draw_project_picker(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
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

    let area = centered_rect_clamped(84, 78, 56, 16, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);

    let mode_tag = if *editing { "INSERT" } else { "NORMAL" };
    let title = if state.pending_save_request.is_some() {
        format!(" Choose or Init Project to Save Request [{mode_tag}] ")
    } else if *allow_dismiss {
        format!(" Open / Initialize Project [{mode_tag}] ")
    } else {
        format!(" Welcome to xmres — Open, Init, or Scratchpad [{mode_tag}] ")
    };
    let outer = modal_block(title, theme.modal_border_style());
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Min(6),
            Constraint::Length(2),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!(" Current: {}", cwd.display())).style(theme.muted_style()),
        chunks[0],
    );

    state.layout.modal_input = chunks[1];
    let input_active = *view == PickerView::PathInput;
    let input_border = if input_active {
        Style::default().fg(if *editing {
            theme.success
        } else {
            theme.warning
        })
    } else {
        theme.border_style(false)
    };
    let input_max = chunks[1].width.saturating_sub(4) as usize;
    let mut input_spans = vec![Span::raw(" ")];
    input_spans.extend(render_inline_with_cursor(
        path_input,
        input_active && *editing,
        input_max,
        false,
        theme,
    ));
    frame.render_widget(
        Paragraph::new(Line::from(input_spans)).block(modal_block("[1] Project Path", input_border)),
        chunks[1],
    );

    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(chunks[2]);
    state.layout.modal_left = panes[0];
    state.layout.modal_right = panes[1];

    let recent_active = *view == PickerView::Recent;
    let recent_items: Vec<ListItem> = if recent.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            " (no recent projects)",
            theme.muted_style(),
        )))]
    } else {
        recent
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let is_sel = recent_active && i == *recent_selected;
                let style = if is_sel {
                    theme.selection_style()
                } else {
                    theme.text_style()
                };
                ListItem::new(format!(" {} ({})", p.name, p.path.display())).style(style)
            })
            .collect()
    };
    let mut recent_state = ListState::default();
    if !recent.is_empty() {
        recent_state.select(Some((*recent_selected).min(recent.len() - 1)));
    }
    let recent_block = modal_block(
        "[2] Recent Projects",
        if recent_active {
            Style::default().fg(theme.warning)
        } else {
            theme.border_style(false)
        },
    );
    let recent_inner = recent_block.inner(panes[0]);
    frame.render_stateful_widget(
        List::new(recent_items).block(recent_block),
        panes[0],
        &mut recent_state,
    );
    state.layout.modal_left_scroll = recent_state.offset();
    render_scrollbar(frame, recent_inner, recent.len(), *recent_selected, theme);

    let browse_active = *view == PickerView::Browse;
    let dir_items: Vec<ListItem> = if dir_entries.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            " (no subfolders — Backspace for parent)",
            theme.muted_style(),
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
                            .fg(theme.success)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::raw("")
                };
                let line = Line::from(vec![
                    Span::raw(if is_sel { "▸ " } else { "  " }),
                    Span::styled(format!("{}/", d.name), theme.text_style()),
                    badge,
                ]);
                let style = if is_sel {
                    theme.selection_style()
                } else {
                    Style::default()
                };
                ListItem::new(line).style(style)
            })
            .collect()
    };
    let mut dir_state = ListState::default();
    if !dir_entries.is_empty() {
        dir_state.select(Some((*dir_selected).min(dir_entries.len() - 1)));
    }
    let browse_block = modal_block(
        format!("[3] Browse: {}", browse_dir.display()),
        if browse_active {
            Style::default().fg(theme.warning)
        } else {
            theme.border_style(false)
        },
    );
    let browse_inner = browse_block.inner(panes[1]);
    frame.render_stateful_widget(
        List::new(dir_items).block(browse_block),
        panes[1],
        &mut dir_state,
    );
    state.layout.modal_right_scroll = dir_state.offset();
    render_scrollbar(frame, browse_inner, dir_entries.len(), *dir_selected, theme);

    let footer_msg = if let Some(err) = error {
        Line::from(Span::styled(
            format!(" Error: {err}"),
            Style::default().fg(theme.danger),
        ))
    } else if *editing {
        Line::from(Span::styled(
            " Esc: Normal  •  Ctrl+Space: Autocomplete  •  Enter: Open",
            theme.muted_style(),
        ))
    } else {
        Line::from(Span::styled(
            " 1-3/Tab/Click: Panel  •  i: Edit Path  •  Enter: Open  •  Ctrl+N: Init  •  Esc/x: Scratchpad",
            theme.muted_style(),
        ))
    };
    frame.render_widget(
        Paragraph::new(footer_msg).wrap(Wrap { trim: false }),
        chunks[3],
    );
}

fn draw_new_request_modal(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    let ModalState::NewRequest {
        name,
        collection,
        active_field,
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect_clamped(58, 36, 44, 10, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);
    let outer = modal_block(" New Request ", theme.modal_border_style());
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

    let field_max = chunks[0].width.saturating_sub(4) as usize;
    let name_border = if *active_field == 0 {
        Style::default().fg(theme.success)
    } else {
        theme.border_style(false)
    };
    let col_border = if *active_field == 1 {
        Style::default().fg(theme.success)
    } else {
        theme.border_style(false)
    };

    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(
            name,
            *active_field == 0,
            field_max,
            false,
            theme,
        )))
        .block(modal_block("Request Name", name_border)),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(
            collection,
            *active_field == 1,
            field_max,
            false,
            theme,
        )))
        .block(modal_block("Collection ID", col_border)),
        chunks[1],
    );
    frame.render_widget(
        Paragraph::new(" Tab: Switch Field  •  Enter: Create  •  Esc: Cancel")
            .style(theme.muted_style()),
        chunks[2],
    );
}

fn draw_rename_modal(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    let ModalState::RenameRequest { name, .. } = &state.modal else {
        return;
    };
    let area = centered_rect_clamped(54, 20, 42, 5, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);
    let max_cells = area.width.saturating_sub(4) as usize;
    frame.render_widget(
        Paragraph::new(Line::from(render_inline_with_cursor(
            name, true, max_cells, false, theme,
        )))
        .block(modal_block(
            " Rename Request (Enter: Save, Esc: Cancel) ",
            Style::default().fg(theme.success),
        )),
        area,
    );
}

fn draw_confirm_delete_modal(frame: &mut Frame, label: &str, theme: &Theme) {
    let area = centered_rect_clamped(50, 22, 42, 7, frame.area());
    frame.render_widget(Clear, area);
    let text = format!(
        "\n Delete `{label}`?\n\n Press 'y' or Enter to confirm, 'n' or Esc to cancel."
    );
    frame.render_widget(
        Paragraph::new(text)
            .style(theme.text_style())
            .wrap(Wrap { trim: false })
            .block(modal_block(
                " Confirm Delete ",
                Style::default().fg(theme.danger),
            )),
        area,
    );
}

fn draw_confirm_unsaved_modal(frame: &mut Frame, request_name: &str, theme: &Theme) {
    let area = centered_rect_clamped(54, 24, 46, 8, frame.area());
    frame.render_widget(Clear, area);
    let text = format!(
        "\n Unsaved changes in `{request_name}`.\n\n [s] Save & continue   [d] Discard   [Esc] Cancel"
    );
    frame.render_widget(
        Paragraph::new(text)
            .style(theme.text_style())
            .wrap(Wrap { trim: false })
            .block(modal_block(
                " Unsaved Changes ",
                Style::default().fg(theme.warning),
            )),
        area,
    );
}

fn draw_history_modal(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    let ModalState::History {
        entries,
        selected,
        search,
        searching,
        detail_scroll,
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect_clamped(88, 82, 60, 16, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);

    let outer = modal_block(
        format!(" Execution History ({}) ", entries.len()),
        theme.modal_border_style(),
    );
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let vchunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(inner);

    // Search bar
    state.layout.modal_input = vchunks[0];
    let mut s_spans = vec![Span::styled(" / ", theme.warning_badge()), Span::raw(" ")];
    let s_max = vchunks[0].width.saturating_sub(10) as usize;
    if *searching {
        s_spans.extend(render_inline_with_cursor(search, true, s_max, false, theme));
    } else if search.as_str().is_empty() {
        s_spans.push(Span::styled(
            "Press '/' to search history (method, name, URL)...",
            theme.muted_style(),
        ));
    } else {
        s_spans.push(Span::styled(
            search.as_str().to_string(),
            Style::default().fg(theme.warning),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(s_spans)).style(theme.surface_style()),
        vchunks[0],
    );

    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
        .split(vchunks[1]);
    state.layout.modal_left = panes[0];
    state.layout.modal_right = panes[1];

    // Left: list of executions
    let left_block = modal_block(" Recent Runs ", theme.border_style(true));
    let left_inner = left_block.inner(panes[0]);
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new(" No history recorded yet.")
                .style(theme.muted_style())
                .block(left_block),
            panes[0],
        );
    } else {
        let sel = (*selected).min(entries.len() - 1);
        let max_url = left_inner.width.saturating_sub(24) as usize;
        let items: Vec<ListItem> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let is_sel = i == sel;
                let is_pinned = state
                    .pinned_history
                    .as_ref()
                    .is_some_and(|p| p.id == e.id);
                let status_span = match e.status {
                    Some(code) => Span::styled(format!("{code:>3} "), theme.status_badge(code)),
                    None => Span::styled("ERR ", theme.danger_badge()),
                };
                let mut row_spans = vec![
                    Span::raw(if is_sel { "▸ " } else { "  " }),
                    status_span,
                ];
                if is_pinned {
                    row_spans.push(Span::styled("[A] ", theme.warning_badge()));
                }
                row_spans.push(Span::styled(
                    format!("{:<6} ", e.method),
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ));
                row_spans.push(Span::styled(
                    truncate_display(&e.resolved_url, max_url),
                    theme.text_style(),
                ));
                let line = Line::from(row_spans);
                let style = if is_sel {
                    theme.selection_style()
                } else {
                    Style::default()
                };
                ListItem::new(line).style(style)
            })
            .collect();
        let mut list_state = ListState::default();
        list_state.select(Some(sel));
        frame.render_stateful_widget(
            List::new(items).block(left_block),
            panes[0],
            &mut list_state,
        );
        state.layout.modal_left_scroll = list_state.offset();
        render_scrollbar(frame, left_inner, entries.len(), sel, theme);
    }

    // Right: selected execution details
    let right_block = modal_block(" Details ", theme.border_style(false));
    let right_inner = right_block.inner(panes[1]);
    if let Some(entry) = entries.get(*selected) {
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    format!("{} ", entry.method),
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(entry.resolved_url.clone(), theme.text_style()),
            ]),
            Line::from(Span::styled(
                format!(
                    "{}  •  {}ms  •  {}",
                    entry.timestamp.format("%Y-%m-%d %H:%M:%S UTC"),
                    entry.duration_ms,
                    format_bytes(entry.size_bytes)
                ),
                theme.muted_style(),
            )),
            Line::from(""),
        ];

        if let Some(err) = &entry.error {
            lines.push(Line::from(Span::styled(
                format!("Error: {err}"),
                Style::default().fg(theme.danger),
            )));
            lines.push(Line::from(""));
        }

        if !entry.assertions.is_empty() {
            lines.push(Line::from(Span::styled(
                "Assertions:",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            )));
            for a in &entry.assertions {
                let (m, c) = if a.passed {
                    ("✓", theme.success)
                } else {
                    ("✗", theme.danger)
                };
                lines.push(Line::from(vec![
                    Span::styled(format!(" {m} "), Style::default().fg(c)),
                    Span::styled(format!("{} — {}", a.expression, a.message), theme.text_style()),
                ]));
            }
            lines.push(Line::from(""));
        }

        if !entry.body_preview.is_empty() {
            lines.push(Line::from(Span::styled(
                "Body Preview:",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            )));
            for l in entry.body_preview.lines().take(80) {
                lines.push(Line::from(Span::styled(l.to_string(), theme.text_style())));
            }
        }

        let total_detail_lines = lines.len();
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .scroll((*detail_scroll, 0))
                .block(right_block),
            panes[1],
        );
        render_scrollbar(
            frame,
            right_inner,
            total_detail_lines,
            *detail_scroll as usize,
            theme,
        );
    } else {
        frame.render_widget(
            Paragraph::new(" Select a run to inspect.")
                .style(theme.muted_style())
                .block(right_block),
            panes[1],
        );
    }

    let compare_hint = if state.pinned_history.is_some() {
        "m: Unpin A  •  c: Compare A vs B"
    } else {
        "m: Pin A  •  c: Compare w/ Current"
    };
    frame.render_widget(
        Paragraph::new(format!(
            " j/k: Select  •  Enter: Replay  •  l: Load  •  {compare_hint}  •  /: Search  •  Esc: Close"
        ))
        .style(theme.muted_style()),
        vchunks[2],
    );
}

fn draw_api_diff_modal(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    let ModalState::ApiDiff {
        old_path,
        new_path,
        active_field,
        editing,
        report,
        error,
        scroll,
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect_clamped(86, 82, 58, 16, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);

    let mode = if *editing { "EDIT" } else { "VIEW" };
    let outer = modal_block(format!(" OpenAPI Spec Diff [{mode}] "), theme.modal_border_style());
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(4),
            Constraint::Length(1),
        ])
        .split(inner);

    for (idx, (label, buf, rect)) in [
        ("Old Spec Path", old_path, chunks[0]),
        ("New Spec Path", new_path, chunks[1]),
    ]
    .into_iter()
    .enumerate()
    {
        let focused = *editing && *active_field == idx;
        let blk = modal_block(format!(" {label} "), theme.border_style(focused));
        let b_inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let spans = render_inline_with_cursor(
            buf,
            focused,
            b_inner.width.saturating_sub(1) as usize,
            false,
            theme,
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), b_inner);
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    if let Some(err) = error {
        lines.push(Line::from(Span::styled(
            format!("Error: {err}"),
            Style::default().fg(theme.danger),
        )));
    } else if let Some(rep) = report {
        lines.push(Line::from(vec![
            Span::styled(
                format!("Version {} -> {}  ", rep.old_version, rep.new_version),
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{} breaking  ", rep.breaking_count),
                Style::default().fg(theme.danger),
            ),
            Span::styled(
                format!("{} non-breaking  ", rep.non_breaking_count),
                Style::default().fg(theme.success),
            ),
            Span::styled(
                format!("{} unknown", rep.unknown_count),
                Style::default().fg(theme.warning),
            ),
        ]));
        lines.push(Line::from(""));
        for c in &rep.changes {
            let (mark, col) = match c.severity {
                xmres_core::openapi_diff::ChangeSeverity::Breaking => ("✗ BREAKING ", theme.danger),
                xmres_core::openapi_diff::ChangeSeverity::Unknown => ("⚠ UNKNOWN  ", theme.warning),
                xmres_core::openapi_diff::ChangeSeverity::NonBreaking => ("+ ADDED    ", theme.success),
            };
            lines.push(Line::from(vec![
                Span::styled(mark, Style::default().fg(col).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{} [{}] ", c.operation, c.path), theme.text_style()),
                Span::styled(c.message.clone(), theme.muted_style()),
            ]));
        }
        if rep.changes.is_empty() {
            lines.push(Line::from(Span::styled(
                "No differences detected between specs.",
                theme.muted_style(),
            )));
        }
    } else {
        lines.push(Line::from(Span::styled(
            "Enter old & new OpenAPI YAML/JSON paths, then press Enter to diff.",
            theme.muted_style(),
        )));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((*scroll, 0)),
        chunks[2],
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" Tab", theme.accent_badge()),
            Span::styled(" Switch Field  ", theme.muted_style()),
            Span::styled("Enter", theme.accent_badge()),
            Span::styled(" Run Diff  ", theme.muted_style()),
            Span::styled("j/k", theme.accent_badge()),
            Span::styled(" Scroll  ", theme.muted_style()),
            Span::styled("Esc", theme.accent_badge()),
            Span::styled(" Close", theme.muted_style()),
        ])),
        chunks[3],
    );
}

fn draw_response_compare_modal(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    let ModalState::ResponseCompare {
        title,
        report,
        scroll,
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect_clamped(88, 82, 60, 16, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);

    let outer = modal_block(format!(" {title} "), theme.modal_border_style());
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(1)])
        .split(inner);

    let mut lines: Vec<Line<'static>> = Vec::new();
    if let Some((ls, rs)) = report.status_changed {
        lines.push(Line::from(vec![
            Span::styled("Status: ", Style::default().fg(theme.accent)),
            Span::styled(format!("{ls:?} -> {rs:?}"), Style::default().fg(theme.warning)),
        ]));
    }
    lines.push(Line::from(vec![
        Span::styled("Timing Δ: ", Style::default().fg(theme.accent)),
        Span::styled(format!("{:+} ms  ", report.duration_diff_ms), theme.text_style()),
        Span::styled("Size Δ: ", Style::default().fg(theme.accent)),
        Span::styled(format!("{:+} B", report.size_diff_bytes), theme.text_style()),
    ]));
    lines.push(Line::from(""));

    if !report.header_diffs.is_empty() {
        lines.push(Line::from(Span::styled(
            "Header Differences:",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )));
        for h in &report.header_diffs {
            lines.push(Line::from(vec![
                Span::styled(format!("  {} ", h.path), Style::default().fg(theme.warning)),
                Span::styled(
                    format!("{:?} -> {:?}", h.left, h.right),
                    theme.muted_style(),
                ),
            ]));
        }
        lines.push(Line::from(""));
    }

    lines.push(Line::from(Span::styled(
        if report.body_is_json {
            "Structural JSON Body Diff:"
        } else {
            "Body Text Diff:"
        },
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    )));

    if report.is_identical() {
        lines.push(Line::from(Span::styled(
            "  Responses are identical.",
            Style::default().fg(theme.success),
        )));
    } else if report.body_is_json {
        if report.body_diffs.is_empty() {
            lines.push(Line::from(Span::styled(
                "  (JSON body is identical)",
                theme.muted_style(),
            )));
        }
        for d in &report.body_diffs {
            let (tag, col) = match d.kind {
                xmres_core::diff::DiffKind::Added => ("+ ", theme.success),
                xmres_core::diff::DiffKind::Removed => ("- ", theme.danger),
                xmres_core::diff::DiffKind::Changed => ("~ ", theme.warning),
            };
            lines.push(Line::from(vec![
                Span::styled(format!("  {tag}"), Style::default().fg(col)),
                Span::styled(format!("{}: ", d.path), theme.text_style()),
                Span::styled(
                    format!(
                        "{} -> {}",
                        d.left.as_deref().unwrap_or("<none>"),
                        d.right.as_deref().unwrap_or("<none>")
                    ),
                    theme.muted_style(),
                ),
            ]));
        }
    } else if let Some(td) = &report.body_text_diff {
        for l in td {
            let col = if l.starts_with('+') {
                theme.success
            } else {
                theme.danger
            };
            lines.push(Line::from(Span::styled(
                format!("  {l}"),
                Style::default().fg(col),
            )));
        }
    }

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((*scroll, 0)),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" j/k", theme.accent_badge()),
            Span::styled(" Scroll  ", theme.muted_style()),
            Span::styled("Esc", theme.accent_badge()),
            Span::styled(" Close", theme.muted_style()),
        ])),
        chunks[1],
    );
}

fn draw_openapi_explorer_modal(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    let ModalState::OpenApiExplorer {
        spec_path,
        editing_path,
        endpoints,
        selected,
        filter,
        filtering,
        error,
    } = &state.modal
    else {
        return;
    };

    let area = centered_rect_clamped(90, 84, 62, 16, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);

    let outer = modal_block(
        format!(" OpenAPI Explorer ({} endpoints) ", endpoints.len()),
        theme.modal_border_style(),
    );
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(inner);

    let path_blk = modal_block(" OpenAPI Spec Path ", theme.border_style(*editing_path));
    let path_inner = path_blk.inner(chunks[0]);
    frame.render_widget(path_blk, chunks[0]);
    let path_spans = render_inline_with_cursor(
        spec_path,
        *editing_path,
        path_inner.width.saturating_sub(1) as usize,
        false,
        theme,
    );
    frame.render_widget(Paragraph::new(Line::from(path_spans)), path_inner);

    let mut f_spans = vec![Span::styled(" / ", theme.warning_badge()), Span::raw(" ")];
    if *filtering {
        f_spans.extend(render_inline_with_cursor(
            filter,
            true,
            chunks[1].width.saturating_sub(8) as usize,
            false,
            theme,
        ));
    } else if filter.as_str().is_empty() {
        f_spans.push(Span::styled(
            "Press '/' to filter endpoints, 'p' to change spec path...",
            theme.muted_style(),
        ));
    } else {
        f_spans.push(Span::styled(
            filter.as_str().to_string(),
            Style::default().fg(theme.warning),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(f_spans)).style(theme.surface_style()),
        chunks[1],
    );

    if let Some(err) = error {
        frame.render_widget(
            Paragraph::new(format!("Error: {err}"))
                .style(Style::default().fg(theme.danger))
                .wrap(Wrap { trim: false }),
            chunks[2],
        );
    } else {
        let q = filter.as_str().trim().to_ascii_lowercase();
        let filtered: Vec<&xmres_core::RequestSpec> = endpoints
            .iter()
            .filter(|r| {
                q.is_empty()
                    || r.name.to_ascii_lowercase().contains(&q)
                    || r.url.to_ascii_lowercase().contains(&q)
                    || r.method.as_str().to_ascii_lowercase().contains(&q)
            })
            .collect();

        let panes = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
            .split(chunks[2]);

        let left_block = modal_block(" Endpoints ", theme.border_style(!*editing_path));
        let left_inner = left_block.inner(panes[0]);
        if filtered.is_empty() {
            frame.render_widget(
                Paragraph::new(" No matching endpoints.")
                    .style(theme.muted_style())
                    .block(left_block),
                panes[0],
            );
        } else {
            let sel = (*selected).min(filtered.len() - 1);
            let max_u = left_inner.width.saturating_sub(12) as usize;
            let items: Vec<ListItem> = filtered
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let is_sel = i == sel;
                    let line = Line::from(vec![
                        Span::raw(if is_sel { "▸ " } else { "  " }),
                        Span::styled(
                            format!("{:<6} ", r.method.as_str()),
                            Style::default()
                                .fg(theme.accent)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(truncate_display(&r.url, max_u), theme.text_style()),
                    ]);
                    ListItem::new(line).style(if is_sel {
                        theme.selection_style()
                    } else {
                        Style::default()
                    })
                })
                .collect();
            let mut list_state = ListState::default();
            list_state.select(Some(sel));
            frame.render_stateful_widget(
                List::new(items).block(left_block),
                panes[0],
                &mut list_state,
            );
        }

        let right_block = modal_block(" Endpoint Details ", theme.border_style(false));
        if let Some(req) = filtered.get((*selected).min(filtered.len().saturating_sub(1))) {
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        format!("{} ", req.method.as_str()),
                        Style::default()
                            .fg(theme.accent)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(req.name.clone(), theme.text_style()),
                ]),
                Line::from(Span::styled(req.url.clone(), theme.muted_style())),
                Line::from(""),
            ];
            if !req.headers.is_empty() {
                lines.push(Line::from(Span::styled(
                    format!("Headers ({}):", req.headers.len()),
                    Style::default().fg(theme.accent),
                )));
                for h in &req.headers {
                    lines.push(Line::from(Span::styled(
                        format!("  {}: {}", h.key, h.value),
                        theme.text_style(),
                    )));
                }
                lines.push(Line::from(""));
            }
            if !req.query.is_empty() {
                lines.push(Line::from(Span::styled(
                    format!("Query Params ({}):", req.query.len()),
                    Style::default().fg(theme.accent),
                )));
                for qp in &req.query {
                    lines.push(Line::from(Span::styled(
                        format!("  {}={}", qp.key, qp.value),
                        theme.text_style(),
                    )));
                }
                lines.push(Line::from(""));
            }
            if let xmres_core::RequestBody::Json(body) = &req.body {
                lines.push(Line::from(Span::styled(
                    "Sample JSON Body:",
                    Style::default().fg(theme.accent),
                )));
                for l in body.lines().take(25) {
                    lines.push(Line::from(Span::styled(l.to_string(), theme.text_style())));
                }
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .block(right_block),
                panes[1],
            );
        } else {
            frame.render_widget(
                Paragraph::new(" Select an endpoint.")
                    .style(theme.muted_style())
                    .block(right_block),
                panes[1],
            );
        }
    }

    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" Enter", theme.accent_badge()),
            Span::styled(" Load Endpoint  ", theme.muted_style()),
            Span::styled("/", theme.accent_badge()),
            Span::styled(" Filter  ", theme.muted_style()),
            Span::styled("p", theme.accent_badge()),
            Span::styled(" Spec Path  ", theme.muted_style()),
            Span::styled("Esc", theme.accent_badge()),
            Span::styled(" Close", theme.muted_style()),
        ])),
        chunks[3],
    );
}

fn draw_env_manager_modal(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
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

    let area = centered_rect_clamped(84, 78, 56, 16, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);

    let outer = modal_block(
        " Environment Manager (Tab: Switch Pane, Esc: Close) ",
        theme.modal_border_style(),
    );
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
    state.layout.modal_left = panes[0];
    state.layout.modal_right = panes[1];

    let (env_len, env_items, right_title, entry_count, entry_items) = {
        let tab = state.tab();
        let default_env = tab.project.default_environment.as_deref();
        let env_len = tab.environments.len();
        let env_items: Vec<ListItem<'static>> = tab
            .environments
            .iter()
            .enumerate()
            .map(|(i, env)| {
                let active_mark = if i == tab.active_env_idx { "●" } else { " " };
                let default_mark = if default_env == Some(env.name.as_str()) {
                    " ★"
                } else {
                    ""
                };
                let style = if i == *env_selected {
                    theme.selection_style()
                } else if i == tab.active_env_idx {
                    Style::default().fg(theme.success)
                } else {
                    theme.text_style()
                };
                ListItem::new(format!(
                    " {active_mark} {}{default_mark} ({})",
                    env.name,
                    env.variables.len() + env.secrets.len()
                ))
                .style(style)
            })
            .collect();

        let selected_env = tab.environments.get(*env_selected);
        let right_title = match selected_env {
            Some(e) => format!(" Variables & Secrets: {} ", e.name),
            None => " Variables & Secrets ".to_string(),
        };
        let mut entry_items: Vec<ListItem<'static>> = Vec::new();
        let mut entry_count = 0usize;
        if let Some(env) = selected_env {
            let rows = sorted_env_entries(env);
            entry_count = rows.len();
            for (i, (is_sec, k, v)) in rows.into_iter().enumerate() {
                let badge = if is_sec { "[SEC]" } else { "[VAR]" };
                let line_text = format!(" {badge} {k} = {v}");
                let style = if *focus == EnvManagerFocus::Entries && i == *entry_selected {
                    theme.selection_style()
                } else if is_sec {
                    Style::default().fg(theme.warning)
                } else {
                    theme.text_style()
                };
                entry_items.push(ListItem::new(line_text).style(style));
            }
        }
        if entry_items.is_empty() {
            entry_items.push(
                ListItem::new("  (empty — press 'a' to add variable, 's' to add secret)")
                    .style(theme.muted_style()),
            );
        }
        (env_len, env_items, right_title, entry_count, entry_items)
    };

    let left_block = modal_block(
        " Environments ",
        theme.border_style(*focus == EnvManagerFocus::EnvList),
    );
    let left_inner = left_block.inner(panes[0]);
    let mut env_list_state = ListState::default();
    if env_len > 0 {
        env_list_state.select(Some((*env_selected).min(env_len - 1)));
    }
    frame.render_stateful_widget(
        List::new(env_items).block(left_block),
        panes[0],
        &mut env_list_state,
    );
    let left_offset = env_list_state.offset();
    render_scrollbar(frame, left_inner, env_len, *env_selected, theme);

    let right_block = modal_block(
        right_title,
        theme.border_style(*focus == EnvManagerFocus::Entries),
    );
    let right_inner = right_block.inner(panes[1]);
    let mut entry_list_state = ListState::default();
    if entry_count > 0 {
        entry_list_state.select(Some((*entry_selected).min(entry_count - 1)));
    }
    frame.render_stateful_widget(
        List::new(entry_items).block(right_block),
        panes[1],
        &mut entry_list_state,
    );
    let right_offset = entry_list_state.offset();
    render_scrollbar(frame, right_inner, entry_count, *entry_selected, theme);
    state.layout.modal_left_scroll = left_offset;
    state.layout.modal_right_scroll = right_offset;

    let hint = match focus {
        EnvManagerFocus::EnvList => {
            " Enter: Activate | n: New | r: Rename | d: Delete | *: Set Default | Tab: Entries"
        }
        EnvManagerFocus::Entries => {
            " a: Add Var | s: Add Secret | Enter/e: Edit | d: Delete | Tab: Environments"
        }
    };
    let footer_lines = if let Some(err) = error
        && matches!(sub_modal, EnvManagerSubModal::None)
    {
        vec![
            Line::from(Span::styled(
                format!(" Error: {err}"),
                Style::default().fg(theme.danger),
            )),
            Line::from(Span::styled(hint, theme.muted_style())),
        ]
    } else {
        vec![
            Line::from(Span::styled(
                " ● Active   ★ Default",
                Style::default().fg(theme.success),
            )),
            Line::from(Span::styled(hint, theme.muted_style())),
        ]
    };
    frame.render_widget(Paragraph::new(footer_lines), vsplit[1]);

    // Sub-modals (displaying any error directly inside the active popup!)
    match sub_modal {
        EnvManagerSubModal::None => {}
        EnvManagerSubModal::CreateEnv { name } => {
            let box_area = centered_rect_clamped(48, 22, 42, 6, frame.area());
            frame.render_widget(Clear, box_area);
            let max_c = box_area.width.saturating_sub(4) as usize;
            let mut lines = vec![Line::from(render_inline_with_cursor(
                name, true, max_c, false, theme,
            ))];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(
                    format!("Error: {err}"),
                    Style::default().fg(theme.danger),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines).block(modal_block(
                    " New Environment (Enter: Create, Esc: Cancel) ",
                    Style::default().fg(theme.success),
                )),
                box_area,
            );
        }
        EnvManagerSubModal::RenameEnv { old_name, name } => {
            let box_area = centered_rect_clamped(48, 22, 42, 6, frame.area());
            frame.render_widget(Clear, box_area);
            let max_c = box_area.width.saturating_sub(4) as usize;
            let mut lines = vec![Line::from(render_inline_with_cursor(
                name, true, max_c, false, theme,
            ))];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(
                    format!("Error: {err}"),
                    Style::default().fg(theme.danger),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines).block(modal_block(
                    format!(" Rename `{old_name}` (Enter: Save, Esc: Cancel) "),
                    Style::default().fg(theme.warning),
                )),
                box_area,
            );
        }
        EnvManagerSubModal::ConfirmDeleteEnv { name } => {
            draw_confirm_delete_modal(frame, &format!("environment `{name}`"), theme);
        }
        EnvManagerSubModal::ConfirmDeleteEntry { is_secret, key } => {
            let kind = if *is_secret { "secret" } else { "variable" };
            draw_confirm_delete_modal(frame, &format!("{kind} `{key}`"), theme);
        }
        EnvManagerSubModal::EditVar {
            original_key,
            key,
            value,
            active_field,
        } => {
            let box_area = centered_rect_clamped(58, 30, 46, 8, frame.area());
            frame.render_widget(Clear, box_area);
            let title = if original_key.is_some() {
                " Edit Variable (Tab: Field, Enter: Save, Esc: Cancel) "
            } else {
                " New Variable (Tab: Field, Enter: Save, Esc: Cancel) "
            };
            let max_c = box_area.width.saturating_sub(12) as usize;
            let mut key_line = vec![Span::styled(" Key:   ", Style::default().fg(theme.accent))];
            key_line.extend(render_inline_with_cursor(
                key,
                *active_field == 0,
                max_c,
                false,
                theme,
            ));
            let mut val_line = vec![Span::styled(" Value: ", Style::default().fg(theme.accent))];
            val_line.extend(render_inline_with_cursor(
                value,
                *active_field == 1,
                max_c,
                false,
                theme,
            ));
            let mut lines = vec![Line::from(key_line), Line::from(""), Line::from(val_line)];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!(" Error: {err}"),
                    Style::default().fg(theme.danger),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines).block(modal_block(title, Style::default().fg(theme.success))),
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
            let box_area = centered_rect_clamped(62, 36, 48, 10, frame.area());
            frame.render_widget(Clear, box_area);
            let title = if original_key.is_some() {
                " Edit Secret (Tab: Field, Enter: Save, Esc: Cancel) "
            } else {
                " New Secret (Tab: Field, Enter: Save, Esc: Cancel) "
            };
            let max_c = box_area.width.saturating_sub(12) as usize;
            let src_label = match source {
                SecretSource::Auto => "Auto (Env -> Keyring -> .secrets.local)",
                SecretSource::File => "File (.xmres/.secrets.local)",
                SecretSource::Keyring => "Keyring (OS Keychain)",
                SecretSource::Env => "Env (System env var only)",
            };
            let mut key_line = vec![Span::styled(" Key:    ", Style::default().fg(theme.accent))];
            key_line.extend(render_inline_with_cursor(
                key,
                *active_field == 0,
                max_c,
                false,
                theme,
            ));

            let mut val_line = vec![Span::styled(" Value:  ", Style::default().fg(theme.accent))];
            if *active_field != 1 && value.as_str().is_empty() && original_key.is_some() {
                val_line.push(Span::styled(
                    "(leave empty to keep existing)",
                    theme.muted_style(),
                ));
            } else {
                // Uses real cursor position via `masked = true`!
                val_line.extend(render_inline_with_cursor(
                    value,
                    *active_field == 1,
                    max_c,
                    true,
                    theme,
                ));
            }

            let src_style = if *active_field == 2 {
                Style::default()
                    .fg(theme.warning)
                    .add_modifier(Modifier::BOLD)
            } else {
                theme.text_style()
            };
            let src_line = vec![
                Span::styled(" Source: ", Style::default().fg(theme.accent)),
                Span::styled(format!("< {src_label} >"), src_style),
            ];

            let mut lines = vec![
                Line::from(key_line),
                Line::from(""),
                Line::from(val_line),
                Line::from(""),
                Line::from(src_line),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!(" Error: {err}"),
                    Style::default().fg(theme.danger),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines).block(modal_block(title, Style::default().fg(theme.warning))),
                box_area,
            );
        }
    }
}

fn draw_help_modal(frame: &mut Frame, scroll: u16, theme: &Theme) {
    let area = centered_rect_clamped(74, 78, 52, 14, frame.area());
    frame.render_widget(Clear, area);

    let heading = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);

    let lines = vec![
        Line::from(Span::styled(" Navigation & Mouse", heading)),
        Line::from("  Mouse Click       Click panes, tabs, collections, KV/Auth/Body pills, or modals"),
        Line::from("  1 / 2 / 3         Focus [1] Collections, [2] Request, [3] Response"),
        Line::from("  Tab / Shift+Tab   Cycle sub-tabs inside active pane"),
        Line::from("  \\                 Toggle Collections sidebar"),
        Line::from("  / (in Sidebar)    Filter collections & requests"),
        Line::from("  Enter (Folder)    Collapse / Expand collection group"),
        Line::from("  z / f             Zoom / Unzoom active pane (Fullscreen)"),
        Line::from("  Ctrl+Arrows / =   Resize panes / Reset pane sizes (or drag borders)"),
        Line::from(""),
        Line::from(Span::styled(" Editing & Requests", heading)),
        Line::from("  u / b / Enter     Edit URL / Body / selected table cell or field"),
        Line::from("  Ctrl+Z / Ctrl+Y   Undo / Redo inside Insert mode"),
        Line::from("  Ctrl+W / Left/Rt  Delete word / Move by word inside Insert mode"),
        Line::from("  Ctrl+F            Format JSON Request Body"),
        Line::from("  Left / Right      Switch Body type (Body tab) or Auth type (Auth tab)"),
        Line::from("  Ctrl+R (Auth)     Toggle reveal/hide auth credentials"),
        Line::from("  a / x / d         Add / Toggle / Delete row in Headers, Query, Tests"),
        Line::from("  e / m / E         $EDITOR / Cycle HTTP method / Environment Manager"),
        Line::from("  r / F5            Send HTTP request (Esc cancels in-flight)"),
        Line::from(""),
        Line::from(Span::styled(" Response, History & App", heading)),
        Line::from("  w / / / n / N     Response: Toggle Wrap / Search / Next / Prev match"),
        Line::from("  PgUp/Dn / g / G   Response: Page scroll / Top / Bottom"),
        Line::from("  y / c             Copy Response/cURL to clipboard / View masked cURL"),
        Line::from("  H                 Open Execution History viewer (inspect & replay)"),
        Line::from("  T                 Cycle Theme (Dark / Light / ANSI / NoColor)"),
        Line::from("  o / [ / ] / Alt#  Open Project / Switch open Project tabs"),
        Line::from("  Ctrl+W (Normal)   Close active Project tab"),
        Line::from("  n / s / Ctrl+S    New Request / Save Request"),
        Line::from("  R / d             Rename / Delete selected Request in Collections"),
        Line::from("  Ctrl+P / ? / q    Command Palette / Help / Quit"),
    ];

    let total = lines.len();
    let block = modal_block(
        " xmres Help (j/k: Scroll, Esc or ?: Close) ",
        theme.modal_border_style(),
    );
    let inner = block.inner(area);
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme.text_style())
            .scroll((scroll, 0))
            .block(block),
        area,
    );
    render_scrollbar(frame, inner, total, scroll as usize, theme);
}

pub fn draw_command_palette(frame: &mut Frame, state: &mut AppState, theme: &Theme) {
    let area = centered_rect_clamped(62, 54, 44, 12, frame.area());
    state.layout.modal_outer = area;
    frame.render_widget(Clear, area);

    let outer = modal_block(" Command Palette (Esc to close) ", theme.modal_border_style());
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!("> {}", state.palette_query)).style(theme.text_style()),
        chunks[0],
    );

    let actions = state.filtered_palette_actions();
    state.layout.modal_left = chunks[1];
    if actions.is_empty() {
        frame.render_widget(
            Paragraph::new(" No matching commands.").style(theme.muted_style()),
            chunks[1],
        );
        return;
    }

    let sel = state.palette_selected.min(actions.len() - 1);
    state.palette_selected = sel;
    let items: Vec<ListItem> = actions
        .iter()
        .enumerate()
        .map(|(i, (_, label))| {
            let style = if i == sel {
                theme.selection_style()
            } else {
                theme.text_style()
            };
            ListItem::new(format!(" {label}")).style(style)
        })
        .collect();
    let mut list_state = ListState::default();
    list_state.select(Some(sel));
    frame.render_stateful_widget(List::new(items), chunks[1], &mut list_state);
    state.layout.modal_left_scroll = list_state.offset();
    render_scrollbar(frame, chunks[1], actions.len(), sel, theme);
}

pub fn draw_var_autocomplete(
    frame: &mut Frame,
    state: &AppState,
    items: &[(bool, String, String)],
    theme: &Theme,
) {
    let max_visible = items.len().min(7) as u16;
    let popup_h = max_visible + 2;
    let popup_w = 50u16.min(frame.area().width.saturating_sub(2));

    let (x, y) = if state.tab().active_field == RequestField::Url && state.layout.url_box.width > 0
    {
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
        .map(|(i, (is_sec, k, v))| {
            let badge = if *is_sec { "[SEC]" } else { "[VAR]" };
            let style = if i == selected {
                theme.selection_style()
            } else if *is_sec {
                Style::default().fg(theme.warning)
            } else {
                Style::default().fg(theme.success)
            };
            ListItem::new(format!(" {badge} {k} = {v}")).style(style)
        })
        .collect();

    let block = modal_block(
        " Variables (Tab/Enter: Insert, Esc: Hide) ",
        theme.modal_border_style(),
    );
    let inner = block.inner(area);
    let mut list_state = ListState::default();
    list_state.select(Some(selected));
    frame.render_stateful_widget(List::new(list_items).block(block), area, &mut list_state);
    render_scrollbar(frame, inner, items.len(), selected, theme);
}
