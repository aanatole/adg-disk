//! Thème visuel sombre moderne "Cendre" pour egui.

use cendre_core::Confidence;
use cendre_sources::SourceCategory;
use egui::{Color32, CornerRadius, FontId, Stroke, Style, TextStyle, Visuals};

pub const BG_CANVAS: Color32 = Color32::from_rgb(13, 15, 20);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(18, 21, 28);
pub const BG_CARD: Color32 = Color32::from_rgb(23, 26, 35);
pub const BG_MODAL: Color32 = Color32::from_rgb(26, 30, 41);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(31, 36, 48);
pub const BG_HOVER: Color32 = Color32::from_rgb(41, 47, 62);
pub const BG_EXTREME: Color32 = Color32::from_rgb(10, 12, 16);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(38, 43, 56);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(56, 64, 84);
pub const BORDER_MODAL: Color32 = Color32::from_rgb(76, 86, 114);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(237, 240, 247);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(156, 165, 184);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(112, 122, 142);

pub const ACCENT_EMBER: Color32 = Color32::from_rgb(235, 107, 52);
pub const ACCENT_EMBER_HOVER: Color32 = Color32::from_rgb(245, 125, 72);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(242, 172, 68);
pub const ACCENT_SKY: Color32 = Color32::from_rgb(86, 168, 245);

pub const OK_GREEN: Color32 = Color32::from_rgb(76, 198, 130);
pub const WARN_YELLOW: Color32 = Color32::from_rgb(236, 186, 68);
pub const DANGER_RED: Color32 = Color32::from_rgb(235, 92, 99);

pub fn apply_cendre_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_MODAL;
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.window_stroke = Stroke::new(1.2, BORDER_MODAL);
    let popup_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 20,
        spread: 2,
        color: Color32::from_black_alpha(150),
    };
    visuals.popup_shadow = popup_shadow;
    visuals.window_shadow = popup_shadow;
    visuals.faint_bg_color = Color32::from_rgb(28, 32, 42);
    visuals.extreme_bg_color = BG_EXTREME;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.hyperlink_color = ACCENT_SKY;

    visuals.selection.bg_fill = ACCENT_EMBER.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_EMBER);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(7);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);

    visuals.widgets.active.bg_fill = ACCENT_EMBER;
    visuals.widgets.active.weak_bg_fill = ACCENT_EMBER;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_EMBER_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);

    visuals.widgets.open.bg_fill = BG_HOVER;
    visuals.widgets.open.weak_bg_fill = BG_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.open.corner_radius = CornerRadius::same(7);

    let mut style = Style {
        visuals,
        ..Default::default()
    };
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(19.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(13.5));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(13.0));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.5));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(12.5));

    style.interaction.selectable_labels = true;
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(11.0, 6.0);
    style.spacing.scroll.bar_width = 7.0;

    ctx.set_theme(egui::Theme::Dark);
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub fn confidence_color(conf: Confidence) -> Color32 {
    match conf {
        Confidence::Certain => OK_GREEN,
        Confidence::Strong => ACCENT_SKY,
        Confidence::Medium => WARN_YELLOW,
        Confidence::Observed => ACCENT_AMBER,
        Confidence::None => TEXT_MUTED,
    }
}

pub fn category_color(cat: SourceCategory) -> Color32 {
    match cat {
        SourceCategory::Dev => ACCENT_EMBER,
        SourceCategory::PackageManager => ACCENT_SKY,
        SourceCategory::System => Color32::from_rgb(167, 139, 250),
        SourceCategory::Container => Color32::from_rgb(56, 189, 178),
        SourceCategory::Virtualization => ACCENT_AMBER,
        SourceCategory::Browser => Color32::from_rgb(244, 107, 148),
        SourceCategory::Desktop => OK_GREEN,
    }
}

/// Palette harmonieuse et adoucie pour treemap et graphiques sur fond sombre.
pub fn palette_color(seed: u32) -> Color32 {
    const PALETTE: [Color32; 10] = [
        Color32::from_rgb(198, 92, 54),
        Color32::from_rgb(68, 136, 198),
        Color32::from_rgb(72, 166, 118),
        Color32::from_rgb(206, 152, 58),
        Color32::from_rgb(144, 108, 196),
        Color32::from_rgb(56, 164, 158),
        Color32::from_rgb(196, 88, 126),
        Color32::from_rgb(118, 158, 72),
        Color32::from_rgb(210, 118, 72),
        Color32::from_rgb(98, 128, 204),
    ];
    PALETTE[(seed as usize) % PALETTE.len()]
}
