use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};

use crate::state::{AppState, CollectionTreeRow, FocusPane};
use crate::theme::Theme;
use crate::views::widgets::{pane_title, render_inline_with_cursor, render_scrollbar};

pub fn draw_collections(frame: &mut Frame, area: Rect, state: &mut AppState, theme: &Theme) {
    let active = state.focus == FocusPane::Collections;
    let total_reqs = state.tab().total_request_count();
    let title = if total_reqs > 0 {
        format!("[1] Collections ({total_reqs})")
    } else {
        "[1] Collections".to_string()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.border_style(active))
        .title(pane_title(&title, active, theme));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let show_filter = state.tab().collection_filter_active
        || !state.tab().collection_filter.as_str().trim().is_empty();

    let (filter_area, list_area) = if show_filter && inner.height > 2 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, inner)
    };

    if let Some(f_area) = filter_area {
        let mut spans = vec![Span::styled(" / ", theme.warning_badge()), Span::raw(" ")];
        let max_cells = f_area.width.saturating_sub(5) as usize;
        if state.tab().collection_filter_active {
            spans.extend(render_inline_with_cursor(
                &state.tab().collection_filter,
                true,
                max_cells,
                false,
                theme,
            ));
        } else {
            spans.push(Span::styled(
                state.tab().collection_filter.as_str().to_string(),
                Style::default().fg(theme.warning),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(theme.surface_style()),
            f_area,
        );
    }

    state.layout.collection_list_area = list_area;

    let rows = state.tab().collection_tree_rows();
    if rows.is_empty() {
        let msg = if !state.tab().collection_filter.as_str().trim().is_empty() {
            " No matching requests. Esc to clear."
        } else {
            " No requests yet. Press 'n'."
        };
        frame.render_widget(
            Paragraph::new(Span::styled(msg, theme.muted_style())),
            list_area,
        );
        state.tab_mut().collections_scroll_offset = 0;
        return;
    }

    let selected = state.tab().selected_tree_idx.min(rows.len() - 1);
    state.tab_mut().selected_tree_idx = selected;

    let current_id = state.tab().current_request.id.clone();
    let current_col = state.tab().current_collection_idx;
    let current_dirty = state.tab().is_dirty();

    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let is_sel = i == selected;
            match row {
                CollectionTreeRow::GroupHeader {
                    name,
                    count,
                    collapsed,
                    ..
                } => {
                    let chevron = if *collapsed { "▸ " } else { "▾ " };
                    let line = Line::from(vec![
                        Span::styled(
                            chevron,
                            Style::default()
                                .fg(theme.accent)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            name.clone(),
                            Style::default()
                                .fg(theme.text)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!(" ({count})"), theme.muted_style()),
                    ]);
                    let style = if is_sel {
                        theme.selection_style()
                    } else {
                        Style::default()
                    };
                    ListItem::new(line).style(style)
                }
                CollectionTreeRow::RequestItem {
                    collection_idx,
                    method,
                    name,
                    id,
                    ..
                } => {
                    let is_loaded = current_col == Some(*collection_idx) && *id == current_id;
                    let marker = if is_loaded && current_dirty {
                        Span::styled("● ", Style::default().fg(theme.warning))
                    } else if is_loaded {
                        Span::styled("• ", Style::default().fg(theme.accent))
                    } else {
                        Span::raw("  ")
                    };
                    let line = Line::from(vec![
                        Span::raw("  "),
                        marker,
                        Span::styled(
                            format!("{:<6} ", method.as_str()),
                            Style::default()
                                .fg(theme.method_fg(*method))
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(name.clone(), theme.text_style()),
                    ]);
                    let style = if is_sel {
                        theme.selection_style()
                    } else {
                        Style::default()
                    };
                    ListItem::new(line).style(style)
                }
            }
        })
        .collect();

    let mut list_state = ListState::default();
    list_state.select(Some(selected));
    frame.render_stateful_widget(List::new(items), list_area, &mut list_state);
    state.tab_mut().collections_scroll_offset = list_state.offset();

    render_scrollbar(frame, list_area, rows.len(), selected, theme);
}
