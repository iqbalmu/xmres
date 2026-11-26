pub mod collections;
pub mod modals;
pub mod request;
pub mod response;
pub mod widgets;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::state::{AppState, FocusPane, InputMode, ModalState, RequestTab};
use crate::theme::Theme;
use crate::views::collections::draw_collections;
use crate::views::modals::{draw_command_palette, draw_modals, draw_var_autocomplete};
use crate::views::request::draw_request_pane;
use crate::views::response::draw_response_pane;
use crate::views::widgets::{display_width, split_vertical_2, truncate_display};

const NARROW_TERMINAL_COLS: u16 = 96;

pub fn draw(frame: &mut Frame, state: &mut AppState) {
    let theme = state.theme();

    state.layout.project_tab_rects.clear();
    state.layout.req_tab_rects.clear();
    state.layout.resp_tab_rects.clear();

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .split(frame.area());

    draw_top_bar(frame, root[0], state, &theme);

    let main_area = root[1];
    state.layout.main_area = main_area;

    match state.zoomed_pane {
        Some(FocusPane::Collections) => {
            state.layout.collections_pane = main_area;
            state.layout.request_pane = Rect::default();
            state.layout.response_pane = Rect::default();
            draw_collections(frame, main_area, state, &theme);
        }
        Some(FocusPane::Request) => {
            state.layout.collections_pane = Rect::default();
            state.layout.response_pane = Rect::default();
            state.layout.right_area = main_area;
            state.layout.request_pane = main_area;
            draw_request_pane(frame, main_area, state, &theme);
        }
        Some(FocusPane::Response) => {
            state.layout.collections_pane = Rect::default();
            state.layout.request_pane = Rect::default();
            state.layout.right_area = main_area;
            state.layout.response_pane = main_area;
            draw_response_pane(frame, main_area, state, &theme);
        }
        None => {
            // Responsive layout: auto-collapse sidebar on narrow terminals unless focused on Collections.
            let show_side = state.show_sidebar
                && (main_area.width >= NARROW_TERMINAL_COLS
                    || state.focus == FocusPane::Collections);

            if show_side {
                let side = state.sidebar_pct.clamp(12, 60);
                let cols = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Percentage(side),
                        Constraint::Percentage(100 - side),
                    ])
                    .split(main_area);
                state.layout.collections_pane = cols[0];
                draw_collections(frame, cols[0], state, &theme);
                draw_right_workspace(frame, cols[1], state, &theme);
            } else {
                state.layout.collections_pane = Rect::default();
                draw_right_workspace(frame, main_area, state, &theme);
            }
        }
    }

    draw_footer(frame, root[2], state, &theme);

    draw_modals(frame, state, &theme);

    if state.mode == InputMode::CommandPalette {
        draw_command_palette(frame, state, &theme);
    } else if state.mode == InputMode::Insert
        && matches!(state.modal, ModalState::None)
        && let Some((_after, items)) = state.var_autocomplete_candidates()
    {
        draw_var_autocomplete(frame, state, &items, &theme);
    }
}

fn draw_top_bar(frame: &mut Frame, area: Rect, state: &mut AppState, theme: &Theme) {
    let env_name = state
        .tab()
        .active_environment()
        .map(|e| e.name.as_str())
        .unwrap_or("none");

    let compact = area.width < 105;
    let hist_label = if compact { "" } else { " [H] Hist " };
    let theme_label = if compact {
        ""
    } else {
        match state.theme_kind {
            crate::theme::ThemeKind::Dark => " [T] Dark ",
            crate::theme::ThemeKind::Light => " [T] Light ",
            crate::theme::ThemeKind::Ansi => " [T] ANSI ",
            crate::theme::ThemeKind::NoColor => " [T] Plain ",
        }
    };
    let env_label = format!(" Env: {} ", truncate_display(env_name, 14));
    let open_label = " [o] Open ";
    let help_label = " [?] ";

    let hist_w = display_width(hist_label);
    let theme_w = display_width(theme_label);
    let env_w = display_width(&env_label);
    let open_w = display_width(open_label);
    let help_w = display_width(help_label);

    let mut constraints = vec![Constraint::Min(15)];
    if hist_w > 0 {
        constraints.push(Constraint::Length(hist_w + 1));
    }
    if theme_w > 0 {
        constraints.push(Constraint::Length(theme_w + 1));
    }
    constraints.push(Constraint::Length(env_w + 1));
    constraints.push(Constraint::Length(open_w + 1));
    constraints.push(Constraint::Length(help_w));

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(constraints)
        .split(area);

    let mut col_idx = 1usize;
    if hist_w > 0 {
        state.layout.history_btn = cols[col_idx];
        col_idx += 1;
    } else {
        state.layout.history_btn = Rect::default();
    }
    if theme_w > 0 {
        state.layout.theme_btn = cols[col_idx];
        col_idx += 1;
    } else {
        state.layout.theme_btn = Rect::default();
    }
    state.layout.env_btn = cols[col_idx];
    state.layout.open_btn = cols[col_idx + 1];
    state.layout.help_btn = cols[col_idx + 2];

    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(" xmres ", theme.accent_badge()),
        Span::raw(" "),
    ];
    let left_limit = cols[0].x.saturating_add(cols[0].width);
    let mut cur_x = cols[0].x.saturating_add(display_width(" xmres ") + 1);

    // Reserve space for `+` and mode/loading badges so tabs never overflow into right buttons.
    let mut reserved_right = 4u16; // ` + ` + space
    if state.mode == InputMode::Insert {
        reserved_right = reserved_right.saturating_add(10);
    }
    if state.tab().is_loading {
        reserved_right = reserved_right.saturating_add(11);
    }
    let tab_budget_end = left_limit.saturating_sub(reserved_right);

    if state.tabs.is_empty() {
        let dirty = if state.scratchpad.is_dirty() { "● " } else { "" };
        let label = format!(" {dirty}Scratchpad ");
        let w = display_width(&label);
        if cur_x + w <= tab_budget_end {
            cur_x = cur_x.saturating_add(w);
            spans.push(Span::styled(
                label,
                Style::default()
                    .fg(theme.warning)
                    .add_modifier(Modifier::BOLD),
            ));
        }
    } else {
        let max_tab_name = if state.tabs.len() > 3 { 12 } else { 18 };
        for (idx, tab) in state.tabs.iter().enumerate() {
            let is_active = idx == state.active_tab_idx;
            let dirty = if tab.is_dirty() { "●" } else { "" };
            let short = truncate_display(&tab.project.name, max_tab_name);
            let label = format!(" {}:{short}{dirty} ", idx + 1);
            let w = display_width(&label);
            if cur_x.saturating_add(w) > tab_budget_end {
                break;
            }
            state.layout.project_tab_rects.push((
                idx,
                Rect {
                    x: cur_x,
                    y: cols[0].y,
                    width: w,
                    height: 1,
                },
            ));
            cur_x = cur_x.saturating_add(w + 1);
            let style = if is_active {
                if theme.is_no_color {
                    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(theme.selection_fg)
                        .bg(theme.selection_bg)
                        .add_modifier(Modifier::BOLD)
                }
            } else {
                theme.surface_style()
            };
            spans.push(Span::styled(label, style));
            spans.push(Span::raw(" "));
        }
    }

    let plus_label = " + ";
    let plus_w = display_width(plus_label);
    if cur_x.saturating_add(plus_w) <= left_limit {
        state.layout.new_tab_btn = Rect {
            x: cur_x,
            y: cols[0].y,
            width: plus_w,
            height: 1,
        };
        cur_x = cur_x.saturating_add(plus_w + 1);
        spans.push(Span::styled(
            plus_label,
            theme
                .surface_style()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
    } else {
        state.layout.new_tab_btn = Rect::default();
    }

    if state.mode == InputMode::Insert && cur_x.saturating_add(9) <= left_limit {
        spans.push(Span::styled(" INSERT ", theme.warning_badge()));
        spans.push(Span::raw(" "));
        cur_x = cur_x.saturating_add(9);
    }

    if state.tab().is_loading && cur_x.saturating_add(10) <= left_limit {
        spans.push(Span::styled(" SENDING ", theme.accent_badge()));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(theme.bar_style()),
        cols[0],
    );

    // Render right-side bar buttons cleanly
    frame.render_widget(Paragraph::new("").style(theme.bar_style()), area_after(cols[0], area));

    if hist_w > 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(hist_label, theme.surface_style())),
            state.layout.history_btn,
        );
    }
    if theme_w > 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(theme_label, theme.surface_style())),
            state.layout.theme_btn,
        );
    }
    frame.render_widget(
        Paragraph::new(Span::styled(
            env_label,
            theme.surface_style().fg(theme.warning),
        )),
        state.layout.env_btn,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            open_label,
            theme.surface_style().fg(theme.accent),
        )),
        state.layout.open_btn,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(help_label, theme.surface_style())),
        state.layout.help_btn,
    );
}

fn area_after(left: Rect, total: Rect) -> Rect {
    let x = left.right();
    Rect {
        x,
        y: total.y,
        width: total.right().saturating_sub(x),
        height: total.height,
    }
}

fn draw_right_workspace(frame: &mut Frame, area: Rect, state: &mut AppState, theme: &Theme) {
    state.layout.right_area = area;
    let req_pct = state.request_pct.clamp(20, 80);
    let [req_area, resp_area] = split_vertical_2(area, req_pct);
    state.layout.request_pane = req_area;
    state.layout.response_pane = resp_area;

    draw_request_pane(frame, req_area, state, theme);
    draw_response_pane(frame, resp_area, state, theme);
}

fn draw_footer(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let contextual = match (state.mode, state.focus, state.tab().request_tab) {
        (InputMode::Insert, _, _) => {
            "Esc: Normal  •  Ctrl+Z/Y: Undo/Redo  •  Ctrl+W: Del word  •  Ctrl+S: Save"
        }
        (_, FocusPane::Collections, _) => {
            "/: Filter  •  Enter: Load/Fold  •  n: New  •  R: Rename  •  d: Del  •  \\: Hide"
        }
        (_, FocusPane::Request, RequestTab::Headers | RequestTab::Query) => {
            "a: Add  •  Enter: Edit  •  x: Toggle  •  d: Del  •  r: Send  •  H: Hist"
        }
        (_, FocusPane::Request, RequestTab::Auth) => {
            "Left/Right: Type  •  Enter: Edit  •  Ctrl+R: Reveal  •  r: Send"
        }
        (_, FocusPane::Request, RequestTab::Tests) => {
            "a: Add  •  Enter: Edit  •  d: Del  •  r: Send  •  H: Hist"
        }
        (_, FocusPane::Request, RequestTab::Body) => {
            "u: URL  •  b: Body  •  Left/Right: Type  •  Ctrl+F: Format  •  e: $EDITOR  •  r: Send"
        }
        (_, FocusPane::Response, _) => {
            "/: Search  •  w: Wrap  •  y: Copy  •  z: Zoom  •  H: Hist  •  r: Resend"
        }
    };

    // Split footer: left = status message, right = contextual key hints (never pushed off-screen!).
    let hint_str = format!("{contextual} ");
    let hint_w = display_width(&hint_str).min(area.width.saturating_mul(65) / 100);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(hint_w)])
        .split(area);

    let status_text = if state.status_message.is_empty() {
        format!(" {} ", state.theme_kind.label())
    } else {
        format!(
            " {}",
            truncate_display(&state.status_message, cols[0].width.saturating_sub(2) as usize)
        )
    };
    let status_style = if state.status_is_error {
        theme.bar_style().fg(theme.danger).add_modifier(Modifier::BOLD)
    } else {
        theme.bar_style()
    };

    frame.render_widget(Paragraph::new(status_text).style(status_style), cols[0]);
    frame.render_widget(
        Paragraph::new(truncate_display(&hint_str, cols[1].width as usize))
            .style(theme.bar_style().fg(theme.muted)),
        cols[1],
    );
}
