//! Thème « Verre noir », repris de hdg-hyprland dans sa variante opaque (Noir mat).
//!
//! Règles : le fond reste noir pur, la hiérarchie vient des bords et non d'aplats gris,
//! et `ACCENT` ne marque qu'un état.

use egui::{Color32, CornerRadius, FontId, Stroke, Style, TextStyle, Visuals};
use hdg_disk_core::Confidence;
use hdg_disk_sources::SourceCategory;

pub const BG_CANVAS: Color32 = Color32::from_rgb(0, 0, 0);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(0, 0, 0);
pub const BG_CARD: Color32 = Color32::from_rgb(8, 10, 12);
pub const BG_MODAL: Color32 = Color32::from_rgb(8, 10, 12);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(12, 16, 19);
pub const BG_HOVER: Color32 = Color32::from_rgb(17, 23, 28);
pub const BG_EXTREME: Color32 = Color32::from_rgb(4, 5, 6);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(27, 33, 38);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(43, 51, 58);
pub const BORDER_MODAL: Color32 = Color32::from_rgb(60, 70, 79);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(238, 241, 244);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 166, 176);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(120, 134, 145);

pub const ACCENT: Color32 = Color32::from_rgb(159, 182, 198);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(184, 203, 216);
/// Encre posée sur un aplat `ACCENT`.
pub const ACCENT_INK: Color32 = Color32::from_rgb(10, 14, 17);
pub const ACCENT_COPPER: Color32 = Color32::from_rgb(214, 164, 134);
pub const ACCENT_SKY: Color32 = Color32::from_rgb(134, 176, 219);
pub const ACCENT_LILAC: Color32 = Color32::from_rgb(180, 166, 214);

pub const OK_GREEN: Color32 = Color32::from_rgb(159, 203, 176);
pub const WARN_YELLOW: Color32 = Color32::from_rgb(226, 189, 143);
pub const DANGER_RED: Color32 = Color32::from_rgb(232, 146, 140);

pub fn apply_theme(ctx: &egui::Context) {
    crate::fonts::install(ctx);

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
    visuals.faint_bg_color = BG_CARD;
    visuals.extreme_bg_color = BG_EXTREME;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.hyperlink_color = ACCENT_SKY;

    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(9);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(9);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_MODAL);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(9);

    visuals.widgets.active.bg_fill = BORDER_STRONG;
    visuals.widgets.active.weak_bg_fill = BORDER_STRONG;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(9);

    visuals.widgets.open.bg_fill = BG_HOVER;
    visuals.widgets.open.weak_bg_fill = BG_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.open.corner_radius = CornerRadius::same(9);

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
        Confidence::Observed => ACCENT_LILAC,
        Confidence::None => TEXT_MUTED,
    }
}

pub fn category_color(cat: SourceCategory) -> Color32 {
    match cat {
        SourceCategory::Dev => ACCENT,
        SourceCategory::PackageManager => ACCENT_SKY,
        SourceCategory::System => ACCENT_LILAC,
        SourceCategory::Container => Color32::from_rgb(134, 196, 192),
        SourceCategory::Virtualization => ACCENT_COPPER,
        SourceCategory::Browser => Color32::from_rgb(214, 152, 178),
        SourceCategory::Desktop => OK_GREEN,
    }
}

/// Teintes assourdies pour la treemap et les graphiques : lisibles sous un texte clair, sur fond noir.
pub fn palette_color(seed: u32) -> Color32 {
    const PALETTE: [Color32; 10] = [
        Color32::from_rgb(74, 105, 128),
        Color32::from_rgb(146, 98, 72),
        Color32::from_rgb(70, 118, 94),
        Color32::from_rgb(108, 92, 146),
        Color32::from_rgb(140, 112, 62),
        Color32::from_rgb(58, 116, 118),
        Color32::from_rgb(142, 82, 104),
        Color32::from_rgb(100, 118, 70),
        Color32::from_rgb(76, 98, 158),
        Color32::from_rgb(110, 118, 126),
    ];
    PALETTE[(seed as usize) % PALETTE.len()]
}
