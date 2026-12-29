//! Design tokens extracted from the public Antigravity UI references
//! (antigravity.google simulator + docs screenshots), with Tucano orange as accent.

use iced::widget::{button, container, rule, scrollable, text_editor, text_input};
use iced::{font, Border, Color, Font, Shadow, Theme, Vector};

pub const MONO: Font = Font::MONOSPACE;
pub const MEDIUM: Font = Font {
    weight: font::Weight::Medium,
    ..Font::DEFAULT
};
pub const SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn iced(self) -> Theme {
        match self {
            Self::Dark => Theme::Dark,
            Self::Light => Theme::Light,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub shell_frame: Color,
    pub bg: Color,
    pub sidebar: Color,
    pub panel: Color,
    pub surface: Color,
    pub hover: Color,
    pub pill: Color,
    pub border: Color,
    pub input_border: Color,
    pub hairline: Color,
    pub text: Color,
    pub text_2: Color,
    pub muted: Color,
    pub code_bg: Color,
    pub code_text: Color,
    pub badge_bg: Color,
    pub badge_text: Color,
    pub plus: Color,
    pub minus: Color,
    pub add_bg: Color,
    pub del_bg: Color,
    pub ok_bg: Color,
    pub ok_border: Color,
    pub ok: Color,
    pub minus_bg: Color,
    pub minus_border: Color,
    pub plan_bg: Color,
    pub plan_text: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub on_accent: Color,
    pub stop_bg: Color,
    pub stop_hover: Color,
    pub stop_border: Color,
    pub stop_fg: Color,
}

fn hex(rgb: u32) -> Color {
    Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

impl Palette {
    pub fn of(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                shell_frame: hex(0x131417),
                bg: hex(0x0B0C0E),
                sidebar: hex(0x131417),
                panel: hex(0x0E0F12),
                surface: hex(0x16171B),
                hover: hex(0x1E2026),
                pill: hex(0x23252C),
                border: Color {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.08,
                },
                input_border: Color {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.14,
                },
                hairline: Color {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.06,
                },
                text: hex(0xE8EAED),
                text_2: hex(0xC4C7C5),
                muted: hex(0x9AA0A6),
                code_bg: hex(0x1F2126),
                code_text: hex(0xC3CEE0),
                badge_bg: hex(0x3A3112),
                badge_text: hex(0xF6C945),
                plus: hex(0x81C995),
                minus: hex(0xF28B82),
                add_bg: hex(0x12301C),
                del_bg: hex(0x3D1214),
                ok_bg: hex(0x0F2415),
                ok_border: hex(0x1D4027),
                ok: hex(0x81C995),
                minus_bg: hex(0x3D1214),
                minus_border: hex(0x5E2124),
                plan_bg: hex(0x1B2A40),
                plan_text: hex(0x8AB4F8),
                accent: hex(0xF97316),
                accent_hover: hex(0xFB923C),
                on_accent: hex(0xFFFFFF),
                stop_bg: hex(0x351C1F),
                stop_hover: hex(0x472327),
                stop_border: hex(0x5A272C),
                stop_fg: hex(0xEF4444),
            },
            ThemeMode::Light => Self {
                shell_frame: hex(0xF2F3F5),
                bg: hex(0xFFFFFF),
                sidebar: hex(0xF2F3F5),
                panel: hex(0xFAFBFD),
                surface: hex(0xFFFFFF),
                hover: hex(0xEAECEF),
                pill: hex(0xE4E7EC),
                border: hex(0xE2E5E9),
                input_border: hex(0xD0D5DD),
                hairline: hex(0xE7EAEE),
                text: hex(0x1F1F1F),
                text_2: hex(0x3C4043),
                muted: hex(0x5F6368),
                code_bg: hex(0xF1F3F4),
                code_text: hex(0x3C4B63),
                badge_bg: hex(0xFDF3D1),
                badge_text: hex(0x9A6700),
                plus: hex(0x188038),
                minus: hex(0xD93025),
                add_bg: hex(0xE6F4EA),
                del_bg: hex(0xFCE8E6),
                ok_bg: hex(0xE6F4EA),
                ok_border: hex(0xCEEAD6),
                ok: hex(0x188038),
                minus_bg: hex(0xFCE8E6),
                minus_border: hex(0xF6C7C2),
                plan_bg: hex(0xE8F0FE),
                plan_text: hex(0x1967D2),
                accent: hex(0xEA580C),
                accent_hover: hex(0xF97316),
                on_accent: hex(0xFFFFFF),
                stop_bg: hex(0xFEE2E2),
                stop_hover: hex(0xFECACA),
                stop_border: hex(0xFCA5A5),
                stop_fg: hex(0xDC2626),
            },
        }
    }
}

fn border(color: Color, width: f32, radius: f32) -> Border {
    Border {
        color,
        width,
        radius: radius.into(),
    }
}

// ---------- containers ----------

pub fn fill(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(bg.into()),
        ..Default::default()
    }
}

pub fn boxed(bg: Color, line: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(bg.into()),
        border: border(line, 1.0, radius),
        ..Default::default()
    }
}

/// Orca-style floating workspace card sitting inside the quiet `shell_frame`.
pub fn shell_card(bg: Color, p: Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(bg.into()),
        border: border(p.border, 1.0, 8.0),
        ..Default::default()
    }
}

/// Orca-style rounded pill tab (`radius: 6px`, no heavy underline).
pub fn pill_tab(p: Palette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let (bg, fg, line) = if active {
            (p.pill, p.text, p.border)
        } else if matches!(s, button::Status::Hovered | button::Status::Pressed) {
            (p.hover, p.text, Color::TRANSPARENT)
        } else {
            (Color::TRANSPARENT, p.muted, Color::TRANSPARENT)
        };
        btn(Some(bg), fg, line, 6.0)
    }
}

/// Compact conversation/worktree card in the left sidebar.
pub fn worktree_card_btn(
    p: Palette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let (bg, line) = if active {
            (p.surface, p.input_border)
        } else if matches!(s, button::Status::Hovered | button::Status::Pressed) {
            (p.hover, p.border)
        } else {
            (
                Color {
                    a: 0.45,
                    ..p.surface
                },
                Color::TRANSPARENT,
            )
        };
        btn(Some(bg), if active { p.text } else { p.text_2 }, line, 8.0)
    }
}

pub fn chip(bg: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(bg.into()),
        border: border(Color::TRANSPARENT, 0.0, radius),
        ..Default::default()
    }
}

pub fn composer(p: Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(p.surface.into()),
        border: border(p.input_border, 1.0, 14.0),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.22),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 12.0,
        },
        ..Default::default()
    }
}

pub fn popover_card(p: Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(p.surface.into()),
        border: border(p.border, 1.0, 12.0),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.32),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
        ..Default::default()
    }
}

// ---------- buttons ----------

fn btn(bg: Option<Color>, text: Color, line: Color, radius: f32) -> button::Style {
    button::Style {
        background: bg.map(Into::into),
        text_color: text,
        border: border(line, if line == Color::TRANSPARENT { 0.0 } else { 1.0 }, radius),
        shadow: Shadow::default(),
    }
}

fn hovered(status: button::Status) -> bool {
    matches!(status, button::Status::Hovered | button::Status::Pressed)
}

/// Sidebar rows (New conversation, project, conversation items).
pub fn row_btn(p: Palette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let bg = if active {
            Some(p.pill)
        } else if hovered(s) {
            Some(p.hover)
        } else {
            None
        };
        btn(bg, if active { p.text } else { p.text_2 }, Color::TRANSPARENT, 8.0)
    }
}

/// Small borderless icon buttons (titlebar arrows, panel toggle, copy...).
pub fn icon_btn(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| btn(hovered(s).then_some(p.hover), p.muted, Color::TRANSPARENT, 6.0)
}

/// Side panel tabs: active = filled pill, inactive = muted text.
pub fn tab_btn(p: Palette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let bg = if active {
            Some(p.pill)
        } else if hovered(s) {
            Some(p.hover)
        } else {
            None
        };
        btn(bg, if active { p.text } else { p.muted }, Color::TRANSPARENT, 7.0)
    }
}

/// Bordered dark button, e.g. "Review".
pub fn secondary_btn(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| btn(Some(if hovered(s) { p.pill } else { p.hover }), p.text, p.border, 8.0)
}

/// Clickable card (artifact card in the conversation).
pub fn card_btn(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| btn(Some(if hovered(s) { p.hover } else { p.surface }), p.text, p.border, 10.0)
}

/// Text-only disclosure trigger ("Trabalhou por 0.4s · 2 etapas ›").
pub fn bare_btn(_p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, _| btn(None, Color::TRANSPARENT, Color::TRANSPARENT, 0.0)
}

/// Composer selectors (model / mode).
pub fn selector_btn(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| btn(hovered(s).then_some(p.hover), p.text, Color::TRANSPARENT, 8.0)
}

/// Circular send button.
pub fn send_btn(p: Palette, enabled: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        if enabled {
            btn(
                Some(if hovered(s) { p.accent_hover } else { p.accent }),
                p.on_accent,
                Color::TRANSPARENT,
                999.0,
            )
        } else {
            btn(Some(p.pill), p.muted, p.border, 999.0)
        }
    }
}

/// Circular stop button (active turn).
pub fn stop_btn(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        btn(
            Some(if hovered(s) {
                p.stop_hover
            } else {
                p.stop_bg
            }),
            p.stop_fg,
            p.stop_border,
            999.0,
        )
    }
}

pub fn primary_btn(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        btn(
            Some(if hovered(s) { p.accent_hover } else { p.accent }),
            p.on_accent,
            Color::TRANSPARENT,
            8.0,
        )
    }
}

/// Interactive option row inside the ask_question bar (borderless, Antigravity-style).
pub fn question_option_btn(
    p: Palette,
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let (bg, fg) = if selected {
            (p.plan_bg, p.text)
        } else if hovered(s) {
            (p.hover, p.text)
        } else {
            (Color::TRANSPARENT, p.text)
        };
        btn(Some(bg), fg, Color::TRANSPARENT, 6.0)
    }
}

/// Compact step pill button inside the ask_question bar header.
pub fn question_step_btn(
    p: Palette,
    active: bool,
    answered: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let (bg, fg) = if active {
            (p.pill, p.text)
        } else if answered {
            (p.ok_bg, p.ok)
        } else if hovered(s) {
            (p.hover, p.text)
        } else {
            (Color::TRANSPARENT, p.muted)
        };
        btn(Some(bg), fg, Color::TRANSPARENT, 5.0)
    }
}

/// Subtle borderless "Pular" action button inside the ask_question bar.
pub fn question_skip_btn(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let (bg, fg) = if hovered(s) {
            (Some(p.hover), p.text)
        } else {
            (None, p.muted)
        };
        btn(bg, fg, Color::TRANSPARENT, 6.0)
    }
}

/// Antigravity-style blue submit pill inside the ask_question bar.
pub fn question_submit_btn(
    p: Palette,
    enabled: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let (bg, fg) = if enabled {
            let base = hex(0x2A5EA8);
            let hover = hex(0x3470C4);
            (if hovered(s) { hover } else { base }, hex(0xFFFFFF))
        } else {
            (p.plan_bg, p.plan_text)
        };
        btn(Some(bg), fg, Color::TRANSPARENT, 7.0)
    }
}

// ---------- inputs ----------

/// Borderless input living inside the composer / terminal card.
pub fn bare_input(p: Palette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, _| text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: border(Color::TRANSPARENT, 0.0, 0.0),
        icon: p.muted,
        placeholder: p.muted,
        value: p.text,
        selection: Color { a: 0.35, ..p.accent },
    }
}

pub fn search_input(p: Palette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, s| text_input::Style {
        background: p.surface.into(),
        border: border(
            if matches!(s, text_input::Status::Focused) {
                p.muted
            } else {
                p.border
            },
            1.0,
            8.0,
        ),
        icon: p.muted,
        placeholder: p.muted,
        value: p.text,
        selection: Color { a: 0.35, ..p.accent },
    }
}

/// Shared flat style for syntax-highlighted `text_editor` widgets.
pub fn code_editor(
    p: Palette,
    selection_alpha: f32,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, _| text_editor::Style {
        background: p.bg.into(),
        border: border(Color::TRANSPARENT, 0.0, 0.0),
        icon: p.muted,
        placeholder: p.muted,
        value: p.text,
        selection: Color {
            a: selection_alpha,
            ..p.accent
        },
    }
}

// ---------- misc ----------

pub fn hairline(p: Palette) -> impl Fn(&Theme) -> rule::Style {
    move |_| rule::Style {
        color: p.hairline,
        width: 1,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
    }
}

pub fn thin_scroll(p: Palette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let mut s = scrollable::default(theme, status);
        s.vertical_rail.background = None;
        s.vertical_rail.border = border(Color::TRANSPARENT, 0.0, 4.0);
        s.vertical_rail.scroller.color = p.border;
        s.vertical_rail.scroller.border = border(Color::TRANSPARENT, 0.0, 4.0);
        s.horizontal_rail.background = None;
        s.horizontal_rail.scroller.color = p.border;
        s
    }
}
