use ratatui::style::{Color, Modifier, Style};
use xmres_core::HttpMethod;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeKind {
    #[default]
    Dark,
    Light,
    Ansi,
    NoColor,
}

impl ThemeKind {
    pub fn resolve_initial(saved: Option<&str>) -> Self {
        if std::env::var_os("NO_COLOR").is_some() {
            return Self::NoColor;
        }
        saved.and_then(Self::from_name).unwrap_or(Self::Dark)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            "ansi" | "terminal" => Some(Self::Ansi),
            "no_color" | "nocolor" | "none" => Some(Self::NoColor),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Ansi => "ansi",
            Self::NoColor => "no_color",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Ansi => "ANSI",
            Self::NoColor => "NoColor",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Ansi,
            Self::Ansi => Self::NoColor,
            Self::NoColor => Self::Dark,
        }
    }

    pub fn theme(self) -> Theme {
        match self {
            Self::Dark => Theme::dark(),
            Self::Light => Theme::light(),
            Self::Ansi => Theme::ansi(),
            Self::NoColor => Theme::no_color(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub kind: ThemeKind,
    pub is_no_color: bool,

    pub bg: Color,
    pub bar_bg: Color,
    pub bar_fg: Color,
    pub surface_bg: Color,
    pub input_bg: Color,
    pub input_active_bg: Color,
    pub selection_bg: Color,
    pub selection_fg: Color,

    pub text: Color,
    pub muted: Color,
    pub border_active: Color,
    pub border_inactive: Color,
    pub border_modal: Color,

    pub accent: Color,
    pub accent_fg: Color,
    pub success: Color,
    pub success_fg: Color,
    pub warning: Color,
    pub warning_fg: Color,
    pub danger: Color,
    pub danger_fg: Color,
    pub info: Color,
    pub info_fg: Color,

    pub json_key: Color,
    pub json_string: Color,
    pub json_number: Color,
    pub json_bool: Color,
    pub json_null: Color,
    pub json_punct: Color,
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            kind: ThemeKind::Dark,
            is_no_color: false,
            bg: Color::Reset,
            bar_bg: Color::Rgb(22, 24, 34),
            bar_fg: Color::Rgb(205, 212, 228),
            surface_bg: Color::Rgb(34, 37, 50),
            input_bg: Color::Rgb(28, 31, 42),
            input_active_bg: Color::Rgb(40, 45, 62),
            selection_bg: Color::Rgb(48, 56, 78),
            selection_fg: Color::Rgb(245, 248, 255),
            text: Color::Rgb(226, 232, 244),
            muted: Color::Rgb(126, 134, 154),
            border_active: Color::Rgb(86, 198, 238),
            border_inactive: Color::Rgb(66, 72, 92),
            border_modal: Color::Rgb(86, 198, 238),
            accent: Color::Rgb(86, 198, 238),
            accent_fg: Color::Rgb(15, 18, 26),
            success: Color::Rgb(92, 206, 138),
            success_fg: Color::Rgb(14, 24, 18),
            warning: Color::Rgb(242, 198, 92),
            warning_fg: Color::Rgb(26, 20, 10),
            danger: Color::Rgb(240, 102, 114),
            danger_fg: Color::Rgb(255, 248, 248),
            info: Color::Rgb(104, 152, 246),
            info_fg: Color::Rgb(250, 252, 255),
            json_key: Color::Rgb(110, 206, 242),
            json_string: Color::Rgb(138, 214, 148),
            json_number: Color::Rgb(242, 198, 98),
            json_bool: Color::Rgb(198, 146, 246),
            json_null: Color::Rgb(236, 128, 138),
            json_punct: Color::Rgb(126, 134, 154),
        }
    }

    pub fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            is_no_color: false,
            bg: Color::Reset,
            bar_bg: Color::Rgb(232, 236, 244),
            bar_fg: Color::Rgb(34, 40, 54),
            surface_bg: Color::Rgb(220, 226, 238),
            input_bg: Color::Rgb(242, 245, 250),
            input_active_bg: Color::Rgb(226, 236, 250),
            selection_bg: Color::Rgb(202, 220, 248),
            selection_fg: Color::Rgb(16, 22, 34),
            text: Color::Rgb(28, 34, 48),
            muted: Color::Rgb(104, 114, 134),
            border_active: Color::Rgb(14, 116, 182),
            border_inactive: Color::Rgb(176, 184, 200),
            border_modal: Color::Rgb(14, 116, 182),
            accent: Color::Rgb(14, 116, 182),
            accent_fg: Color::Rgb(255, 255, 255),
            success: Color::Rgb(24, 134, 72),
            success_fg: Color::Rgb(255, 255, 255),
            warning: Color::Rgb(184, 118, 12),
            warning_fg: Color::Rgb(255, 255, 255),
            danger: Color::Rgb(196, 46, 62),
            danger_fg: Color::Rgb(255, 255, 255),
            info: Color::Rgb(38, 96, 206),
            info_fg: Color::Rgb(255, 255, 255),
            json_key: Color::Rgb(14, 108, 168),
            json_string: Color::Rgb(24, 124, 66),
            json_number: Color::Rgb(172, 98, 12),
            json_bool: Color::Rgb(126, 54, 186),
            json_null: Color::Rgb(186, 48, 62),
            json_punct: Color::Rgb(118, 126, 144),
        }
    }

    pub fn ansi() -> Self {
        Self {
            kind: ThemeKind::Ansi,
            is_no_color: false,
            bg: Color::Reset,
            bar_bg: Color::Reset,
            bar_fg: Color::Reset,
            surface_bg: Color::Reset,
            input_bg: Color::Reset,
            input_active_bg: Color::Reset,
            selection_bg: Color::Blue,
            selection_fg: Color::White,
            text: Color::Reset,
            muted: Color::DarkGray,
            border_active: Color::Cyan,
            border_inactive: Color::DarkGray,
            border_modal: Color::Cyan,
            accent: Color::Cyan,
            accent_fg: Color::Black,
            success: Color::Green,
            success_fg: Color::Black,
            warning: Color::Yellow,
            warning_fg: Color::Black,
            danger: Color::Red,
            danger_fg: Color::White,
            info: Color::Blue,
            info_fg: Color::White,
            json_key: Color::Cyan,
            json_string: Color::Green,
            json_number: Color::Yellow,
            json_bool: Color::Magenta,
            json_null: Color::Red,
            json_punct: Color::DarkGray,
        }
    }

    pub fn no_color() -> Self {
        Self {
            kind: ThemeKind::NoColor,
            is_no_color: true,
            bg: Color::Reset,
            bar_bg: Color::Reset,
            bar_fg: Color::Reset,
            surface_bg: Color::Reset,
            input_bg: Color::Reset,
            input_active_bg: Color::Reset,
            selection_bg: Color::Reset,
            selection_fg: Color::Reset,
            text: Color::Reset,
            muted: Color::Reset,
            border_active: Color::Reset,
            border_inactive: Color::Reset,
            border_modal: Color::Reset,
            accent: Color::Reset,
            accent_fg: Color::Reset,
            success: Color::Reset,
            success_fg: Color::Reset,
            warning: Color::Reset,
            warning_fg: Color::Reset,
            danger: Color::Reset,
            danger_fg: Color::Reset,
            info: Color::Reset,
            info_fg: Color::Reset,
            json_key: Color::Reset,
            json_string: Color::Reset,
            json_number: Color::Reset,
            json_bool: Color::Reset,
            json_null: Color::Reset,
            json_punct: Color::Reset,
        }
    }

    pub fn text_style(&self) -> Style {
        if self.is_no_color {
            Style::default()
        } else {
            Style::default().fg(self.text)
        }
    }

    pub fn muted_style(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.muted)
        }
    }

    pub fn bar_style(&self) -> Style {
        if self.is_no_color {
            Style::default()
        } else {
            Style::default().fg(self.bar_fg).bg(self.bar_bg)
        }
    }

    pub fn surface_style(&self) -> Style {
        if self.is_no_color {
            Style::default()
        } else {
            Style::default().fg(self.bar_fg).bg(self.surface_bg)
        }
    }

    pub fn selection_style(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.selection_fg)
                .bg(self.selection_bg)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn accent_badge(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.accent_fg)
                .bg(self.accent)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn success_badge(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.success_fg)
                .bg(self.success)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn warning_badge(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.warning_fg)
                .bg(self.warning)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn danger_badge(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.danger_fg)
                .bg(self.danger)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn border_style(&self, active: bool) -> Style {
        if self.is_no_color {
            if active {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default().add_modifier(Modifier::DIM)
            }
        } else if active {
            Style::default().fg(self.border_active)
        } else {
            Style::default().fg(self.border_inactive)
        }
    }

    pub fn modal_border_style(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(self.border_modal)
        }
    }

    pub fn cursor_style(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
                .fg(self.warning_fg)
                .bg(self.warning)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn search_match_style(&self) -> Style {
        if self.is_no_color {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(self.warning_fg)
                .bg(self.warning)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn method_fg(&self, method: HttpMethod) -> Color {
        if self.is_no_color {
            return Color::Reset;
        }
        match method {
            HttpMethod::Get => self.success,
            HttpMethod::Post => self.info,
            HttpMethod::Put | HttpMethod::Patch => self.warning,
            HttpMethod::Delete => self.danger,
            HttpMethod::Head | HttpMethod::Options => self.json_bool,
        }
    }

    pub fn method_badge(&self, method: HttpMethod) -> Style {
        if self.is_no_color {
            return Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        let (bg, fg) = match method {
            HttpMethod::Get => (self.success, self.success_fg),
            HttpMethod::Post => (self.info, self.info_fg),
            HttpMethod::Put | HttpMethod::Patch => (self.warning, self.warning_fg),
            HttpMethod::Delete => (self.danger, self.danger_fg),
            HttpMethod::Head | HttpMethod::Options => (self.json_bool, self.accent_fg),
        };
        Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
    }

    pub fn status_badge(&self, status: u16) -> Style {
        if self.is_no_color {
            return Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        match status {
            200..=299 => self.success_badge(),
            300..=399 => self.accent_badge(),
            400..=499 => self.warning_badge(),
            _ => self.danger_badge(),
        }
    }
}
