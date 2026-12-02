//! The app's visual language: colour tokens, the global egui style, vector
//! icons and a few small widgets built on them.
//!
//! Everything that decides how the chrome looks lives here, so panels and
//! bars only say *what* to show. The score has its own paper palette
//! (`score_view::Palette`), tuned to sit on these surfaces.

pub mod icons;
pub mod widgets;

pub use icons::Icon;

use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Theme, Visuals, vec2};

/// Accent used for selection, the caret and primary actions (matches the app icon).
const ACCENT_DARK: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x57);
const ACCENT_LIGHT: Color32 = Color32::from_rgb(0xE5, 0x4B, 0x37);

/// Colour tokens of one theme.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub dark: bool,
    /// Window and panel background (the chrome around the score).
    pub canvas: Color32,
    /// Cards, popups and the score paper.
    pub surface: Color32,
    /// Resting fill of controls.
    pub control: Color32,
    /// Hovered fill of controls.
    pub control_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    /// Accent at low opacity, for selected backgrounds.
    pub accent_soft: Color32,
    /// Playback (playhead, sounding notes).
    pub play: Color32,
    pub danger: Color32,
    /// Confirmations ("up to date", "verified").
    pub success: Color32,
}

impl Tokens {
    pub const fn dark() -> Tokens {
        Tokens {
            dark: true,
            canvas: Color32::from_rgb(0x17, 0x18, 0x1C),
            surface: Color32::from_rgb(0x1E, 0x1F, 0x22),
            control: Color32::from_rgb(0x26, 0x28, 0x2E),
            control_hover: Color32::from_rgb(0x30, 0x32, 0x3A),
            border: Color32::from_rgb(0x2C, 0x2E, 0x35),
            text: Color32::from_rgb(0xE6, 0xE6, 0xE9),
            text_muted: Color32::from_rgb(0x8B, 0x8E, 0x98),
            accent: ACCENT_DARK,
            accent_soft: Color32::from_rgba_premultiplied(0x40, 0x1B, 0x16, 0x40),
            play: Color32::from_rgb(0x4E, 0xA8, 0xFF),
            danger: Color32::from_rgb(0xFF, 0x5C, 0x5C),
            success: Color32::from_rgb(0x4C, 0xC3, 0x8A),
        }
    }

    pub const fn light() -> Tokens {
        Tokens {
            dark: false,
            canvas: Color32::from_rgb(0xF2, 0xF2, 0xF5),
            surface: Color32::WHITE,
            control: Color32::from_rgb(0xE8, 0xE8, 0xEC),
            control_hover: Color32::from_rgb(0xDD, 0xDD, 0xE3),
            border: Color32::from_rgb(0xDC, 0xDD, 0xE2),
            text: Color32::from_rgb(0x1F, 0x20, 0x24),
            text_muted: Color32::from_rgb(0x6A, 0x6D, 0x76),
            accent: ACCENT_LIGHT,
            accent_soft: Color32::from_rgba_premultiplied(0x39, 0x12, 0x0D, 0x40),
            play: Color32::from_rgb(0x1E, 0x7B, 0xE6),
            danger: Color32::from_rgb(0xD9, 0x30, 0x30),
            success: Color32::from_rgb(0x1E, 0x8E, 0x5A),
        }
    }

    /// Tokens of the theme a `Ui` is drawn with.
    pub fn of(ui: &egui::Ui) -> Tokens {
        Self::for_dark(ui.visuals().dark_mode)
    }

    pub fn for_dark(dark: bool) -> Tokens {
        if dark { Tokens::dark() } else { Tokens::light() }
    }
}

/// Install the style for both themes; call once at startup.
pub fn install(ctx: &egui::Context) {
    ctx.style_mut_of(Theme::Dark, |s| style(s, Tokens::dark()));
    ctx.style_mut_of(Theme::Light, |s| style(s, Tokens::light()));
}

/// Switch between the dark and light theme.
pub fn set_dark(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });
}

fn style(s: &mut egui::Style, t: Tokens) {
    s.text_styles = [
        (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(17.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();

    let sp = &mut s.spacing;
    sp.item_spacing = vec2(6.0, 6.0);
    sp.button_padding = vec2(10.0, 4.0);
    sp.interact_size = vec2(26.0, 26.0);
    sp.menu_margin = Margin::same(6);
    sp.window_margin = Margin::same(16);
    sp.slider_width = 110.0;
    sp.slider_rail_height = 4.0;
    sp.icon_width = 15.0;
    sp.icon_width_inner = 9.0;
    sp.menu_width = 220.0;

    let mut v = if t.dark { Visuals::dark() } else { Visuals::light() };
    let r6 = CornerRadius::same(6);
    v.panel_fill = t.canvas;
    v.window_fill = t.surface;
    v.window_stroke = Stroke::new(1.0, t.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    let shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if t.dark { 110 } else { 40 }) };
    v.window_shadow = shadow;
    v.popup_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: shadow.color };
    v.faint_bg_color = t.control;
    v.extreme_bg_color = if t.dark { Color32::from_rgb(0x12, 0x13, 0x16) } else { Color32::WHITE };
    v.selection.bg_fill = t.accent_soft;
    v.selection.stroke = Stroke::new(1.0, t.accent);
    v.hyperlink_color = t.accent;
    v.error_fg_color = t.danger;
    v.slider_trailing_fill = true;
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    v.handle_shape = egui::style::HandleShape::Circle;

    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, t.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, t.text);
    w.noninteractive.corner_radius = r6;
    for (state, fill) in
        [(&mut w.inactive, t.control), (&mut w.hovered, t.control_hover), (&mut w.active, t.control_hover), (&mut w.open, t.control)]
    {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.corner_radius = r6;
        state.expansion = 0.0;
    }
    w.inactive.fg_stroke = Stroke::new(1.0, t.text);
    w.hovered.fg_stroke = Stroke::new(1.5, t.text);
    w.active.fg_stroke = Stroke::new(1.5, t.text);
    w.open.fg_stroke = Stroke::new(1.0, t.text);
    w.active.bg_stroke = Stroke::new(1.0, t.accent);
    s.visuals = v;
}
