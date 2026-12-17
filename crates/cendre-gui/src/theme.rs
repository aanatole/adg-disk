//! Thème visuel sombre "Cendre" pour egui.

use cendre_core::Confidence;
use cendre_sources::SourceCategory;
use egui::{Color32, CornerRadius, Stroke, Style, Visuals};

pub const BG_DARK: Color32 = Color32::from_rgb(20, 21, 25);
pub const BG_PANEL: Color32 = Color32::from_rgb(28, 30, 36);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(38, 41, 49);
pub const ACCENT_EMBER: Color32 = Color32::from_rgb(232, 111, 52);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(240, 168, 66);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(154, 161, 174);
pub const OK_GREEN: Color32 = Color32::from_rgb(92, 198, 134);
pub const WARN_YELLOW: Color32 = Color32::from_rgb(235, 193, 74);
#[allow(dead_code)]
pub const DANGER_RED: Color32 = Color32::from_rgb(225, 92, 92);

pub fn apply_cendre_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_DARK;
    visuals.window_fill = BG_PANEL;
    visuals.faint_bg_color = BG_PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(14, 15, 18);
    visuals.selection.bg_fill = ACCENT_EMBER.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_EMBER);
    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 56, 67);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.bg_fill = ACCENT_EMBER;
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    let mut style = Style {
        visuals,
        ..Default::default()
    };
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub fn confidence_color(conf: Confidence) -> Color32 {
    match conf {
        Confidence::Certain => OK_GREEN,
        Confidence::Strong => Color32::from_rgb(104, 180, 238),
        Confidence::Medium => WARN_YELLOW,
        Confidence::Observed => ACCENT_AMBER,
        Confidence::None => Color32::from_rgb(140, 140, 150),
    }
}

pub fn category_color(cat: SourceCategory) -> Color32 {
    match cat {
        SourceCategory::Dev => ACCENT_EMBER,
        SourceCategory::PackageManager => Color32::from_rgb(86, 174, 230),
        SourceCategory::System => Color32::from_rgb(168, 128, 232),
        SourceCategory::Container => Color32::from_rgb(64, 196, 180),
        SourceCategory::Virtualization => Color32::from_rgb(235, 182, 74),
        SourceCategory::Browser => Color32::from_rgb(232, 108, 148),
        SourceCategory::Desktop => OK_GREEN,
    }
}

/// Couleur déterministe et harmonieuse pour un identifiant numérique (propriétaire ou nœud).
pub fn palette_color(seed: u32) -> Color32 {
    const PALETTE: [Color32; 10] = [
        Color32::from_rgb(214, 96, 54),
        Color32::from_rgb(72, 148, 206),
        Color32::from_rgb(88, 176, 126),
        Color32::from_rgb(216, 162, 62),
        Color32::from_rgb(154, 112, 204),
        Color32::from_rgb(64, 176, 166),
        Color32::from_rgb(206, 98, 134),
        Color32::from_rgb(122, 166, 78),
        Color32::from_rgb(220, 124, 78),
        Color32::from_rgb(104, 132, 210),
    ];
    PALETTE[(seed as usize) % PALETTE.len()]
}
