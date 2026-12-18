//! Composants d'interface réutilisables pour un rendu moderne et cohérent.

use cendre_core::format_bytes;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::icons::{Icon, draw_icon, paint_icon};
use crate::theme::{
    ACCENT_EMBER, ACCENT_EMBER_HOVER, ACCENT_SKY, BG_CANVAS, BG_CARD, BG_ELEVATED, BG_HOVER,
    BG_MODAL, BORDER_MODAL, BORDER_STRONG, BORDER_SUBTLE, DANGER_RED, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};

pub fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_CARD)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .inner_margin(Margin::same(14))
}

pub fn subtle_card_frame() -> Frame {
    Frame::new()
        .fill(BG_CANVAS)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .inner_margin(Margin::same(10))
}

pub fn modal_frame(accent_border: Option<Color32>) -> Frame {
    Frame::new()
        .fill(BG_MODAL)
        .corner_radius(CornerRadius::same(14))
        .stroke(Stroke::new(1.5, accent_border.unwrap_or(BORDER_MODAL)))
        .inner_margin(Margin::same(20))
        .shadow(egui::Shadow {
            offset: [0, 14],
            blur: 34,
            spread: 4,
            color: Color32::from_black_alpha(185),
        })
}

pub fn copy_button(ui: &mut Ui, text: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let bg = if response.hovered() {
        BG_HOVER
    } else {
        BG_ELEVATED
    };
    let fg = if response.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, BORDER_SUBTLE),
        StrokeKind::Inside,
    );
    draw_icon(ui.painter(), rect.shrink(5.0), Icon::Copy, fg);
    let clicked = response.clicked();
    let _ = response.on_hover_text("Copier dans le presse-papiers");
    if clicked {
        ui.ctx().copy_text(text.to_owned());
    }
    clicked
}

pub fn kpi_card(ui: &mut Ui, label: &str, value: &str, subtitle: &str, accent: Color32) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width().max(110.0));
        ui.set_min_height(66.0);
        ui.horizontal(|ui| {
            let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(3.5, 58.0), Sense::hover());
            ui.painter()
                .rect_filled(bar_rect, CornerRadius::same(2), accent);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(RichText::new(label).small().color(TEXT_MUTED));
                ui.label(RichText::new(value).size(20.0).strong().color(TEXT_PRIMARY));
                if !subtitle.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(subtitle).small().color(TEXT_SECONDARY))
                            .truncate(),
                    );
                }
            });
        });
    });
}

/// Bouton rond `(?)` avec infobulle détaillée au survol et retour au clic pour épingler.
pub fn help_badge(
    ui: &mut Ui,
    pinned: bool,
    title: &str,
    what_it_is: &str,
    delete_impact: &str,
    safety_label: &str,
    safety_color: Color32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(19.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let active = pinned || response.hovered();

    let fill = if active {
        ACCENT_SKY.gamma_multiply(0.22)
    } else {
        BG_ELEVATED
    };
    let stroke_col = if active { ACCENT_SKY } else { BORDER_STRONG };
    let text_col = if active { ACCENT_SKY } else { TEXT_SECONDARY };

    ui.painter().circle(
        rect.center(),
        rect.width() * 0.45,
        fill,
        Stroke::new(1.0, stroke_col),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        egui::FontId::proportional(11.5),
        text_col,
    );

    response.on_hover_ui(|ui| {
        ui.style_mut().interaction.selectable_labels = true;
        ui.set_max_width(330.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).strong().color(TEXT_PRIMARY));
            pill_badge(ui, safety_label, safety_color);
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new("Qu'est-ce que c'est ?")
                .small()
                .strong()
                .color(TEXT_MUTED),
        );
        ui.label(RichText::new(what_it_is).small().color(TEXT_PRIMARY));
        ui.add_space(6.0);
        ui.label(
            RichText::new("Effet de la suppression")
                .small()
                .strong()
                .color(TEXT_MUTED),
        );
        ui.label(RichText::new(delete_impact).small().color(TEXT_SECONDARY));
        ui.add_space(6.0);
        ui.label(
            RichText::new("Clic pour épingler/masquer cette fiche")
                .small()
                .color(TEXT_MUTED),
        );
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColSpec {
    Fixed(f32),
    Flex(f32),
}

/// Calcule des rectangles de colonnes exactement alignés dans `row_rect`.
pub fn table_columns_rects(row_rect: Rect, specs: &[ColSpec], gap: f32) -> Vec<Rect> {
    if specs.is_empty() {
        return Vec::new();
    }
    let gaps_total = gap * (specs.len().saturating_sub(1) as f32);
    let avail = (row_rect.width() - gaps_total).max(0.0);

    let mut fixed_sum = 0.0f32;
    let mut flex_min_sum = 0.0f32;
    let mut flex_count = 0usize;
    for &spec in specs {
        match spec {
            ColSpec::Fixed(w) => fixed_sum += w.max(0.0),
            ColSpec::Flex(min_w) => {
                flex_min_sum += min_w.max(0.0);
                flex_count += 1;
            }
        }
    }

    let extra_for_flex = if flex_count > 0 {
        (avail - fixed_sum - flex_min_sum).max(0.0) / (flex_count as f32)
    } else {
        0.0
    };

    let mut out = Vec::with_capacity(specs.len());
    let mut x = row_rect.min.x;
    for (idx, &spec) in specs.iter().enumerate() {
        let mut w = match spec {
            ColSpec::Fixed(fw) => fw.max(0.0),
            ColSpec::Flex(min_w) => min_w.max(0.0) + extra_for_flex,
        };
        let remaining = (row_rect.max.x - x).max(0.0);
        if idx + 1 == specs.len() && matches!(spec, ColSpec::Flex(_)) {
            w = remaining;
        } else {
            w = w.min(remaining);
        }
        out.push(Rect::from_min_size(
            Pos2::new(x, row_rect.min.y),
            Vec2::new(w, row_rect.height()),
        ));
        x += w + gap;
    }
    out
}

pub fn pill_badge(ui: &mut Ui, text: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.16))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().strong().color(color));
        });
}

pub fn status_dot(ui: &mut Ui, color: Color32, diameter: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), diameter * 0.45, color);
}

pub fn usage_bar(ui: &mut Ui, ratio: f32, width: f32, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let radius = CornerRadius::same((height * 0.5).round().clamp(1.0, 8.0) as u8);
    ui.painter().rect_filled(rect, radius, BG_ELEVATED);
    let clamped = ratio.clamp(0.0, 1.0);
    if clamped > 0.0 {
        let fill_w = (rect.width() * clamped).max(height.min(rect.width()));
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        ui.painter().rect_filled(fill_rect, radius, color);
    }
}

pub fn segmented_bar(ui: &mut Ui, segments: &[(&str, u64, Color32)], height: f32) {
    let width = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let radius = CornerRadius::same((height * 0.45).round().clamp(2.0, 8.0) as u8);
    ui.painter().rect_filled(rect, radius, BG_ELEVATED);

    let total: u64 = segments.iter().map(|s| s.1).sum();
    if total == 0 {
        return;
    }

    let painter = ui.painter().with_clip_rect(rect);
    let mut x = rect.min.x;
    let pointer = ui.ctx().pointer_hover_pos();
    let mut hovered_info: Option<(&str, u64, f64)> = None;

    for (idx, &(label, bytes, color)) in segments.iter().enumerate() {
        if bytes == 0 {
            continue;
        }
        let frac = bytes as f64 / total as f64;
        let seg_w = if idx + 1 == segments.len() {
            (rect.max.x - x).max(0.0)
        } else {
            ((rect.width() as f64) * frac) as f32
        };
        if seg_w <= 0.5 {
            continue;
        }
        let seg_rect =
            Rect::from_min_size(Pos2::new(x, rect.min.y), Vec2::new(seg_w, rect.height()));
        painter.rect_filled(seg_rect, CornerRadius::ZERO, color);
        if x > rect.min.x {
            painter.line_segment(
                [Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)],
                Stroke::new(1.5, BG_CARD),
            );
        }
        if pointer.is_some_and(|p| seg_rect.contains(p)) {
            hovered_info = Some((label, bytes, frac * 100.0));
        }
        x += seg_w;
    }
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, BORDER_SUBTLE),
        StrokeKind::Inside,
    );

    if let Some((label, bytes, pct)) = hovered_info {
        response.on_hover_text(format!("{label} : {} ({pct:.1}%)", format_bytes(bytes)));
    }
}

pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    let btn = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
        .fill(ACCENT_EMBER)
        .stroke(Stroke::new(1.0, ACCENT_EMBER_HOVER))
        .corner_radius(CornerRadius::same(7));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

pub fn primary_icon_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    icon_text_button(
        ui,
        icon,
        label,
        ACCENT_EMBER,
        ACCENT_EMBER_HOVER,
        BORDER_SUBTLE,
        Color32::WHITE,
    )
}

pub fn danger_icon_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    icon_text_button(
        ui,
        icon,
        label,
        DANGER_RED.gamma_multiply(0.18),
        DANGER_RED.gamma_multiply(0.28),
        DANGER_RED.gamma_multiply(0.6),
        DANGER_RED,
    )
}

pub fn secondary_icon_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    icon_text_button(
        ui,
        icon,
        label,
        BG_ELEVATED,
        BG_HOVER,
        BORDER_STRONG,
        TEXT_PRIMARY,
    )
}

fn icon_text_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    fill: Color32,
    hover_fill: Color32,
    stroke_col: Color32,
    fg: Color32,
) -> Response {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), egui::FontId::proportional(13.0), fg);
    let desired = Vec2::new(galley.size().x + 40.0, 29.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let bg = if response.hovered() { hover_fill } else { fill };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, stroke_col),
        StrokeKind::Inside,
    );

    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.min.x + 16.0, rect.center().y),
        Vec2::splat(14.0),
    );
    draw_icon(ui.painter(), icon_rect, icon, fg);
    ui.painter().galley(
        Pos2::new(rect.min.x + 28.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    response
}

pub fn danger_button(ui: &mut Ui, label: &str) -> Response {
    let btn = egui::Button::new(RichText::new(label).strong().color(DANGER_RED))
        .fill(DANGER_RED.gamma_multiply(0.18))
        .stroke(Stroke::new(1.0, DANGER_RED.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(7));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

pub fn secondary_button(ui: &mut Ui, label: &str) -> Response {
    let btn = egui::Button::new(RichText::new(label).color(TEXT_PRIMARY))
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0, BORDER_STRONG))
        .corner_radius(CornerRadius::same(7));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

pub fn filter_chip(
    ui: &mut Ui,
    selected: bool,
    label: &str,
    dot_color: Option<Color32>,
) -> Response {
    let fill = if selected {
        ACCENT_EMBER.gamma_multiply(0.22)
    } else {
        BG_ELEVATED
    };
    let stroke = if selected {
        Stroke::new(1.0, ACCENT_EMBER)
    } else {
        Stroke::new(1.0, BORDER_SUBTLE)
    };
    let text_col = if selected {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };

    let dot_space = if dot_color.is_some() { 14.0 } else { 0.0 };
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), egui::FontId::proportional(12.5), text_col);
    let desired = Vec2::new(galley.size().x + 22.0 + dot_space, 28.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);

    let bg = if response.hovered() && !selected {
        BG_HOVER
    } else {
        fill
    };
    ui.painter().rect_filled(rect, CornerRadius::same(14), bg);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(14), stroke, StrokeKind::Inside);

    let mut text_x = rect.min.x + 11.0;
    if let Some(col) = dot_color {
        ui.painter()
            .circle_filled(Pos2::new(text_x + 3.5, rect.center().y), 3.5, col);
        text_x += dot_space;
    }
    ui.painter().galley(
        Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        text_col,
    );
    response
}

pub fn sidebar_nav_item(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    active: bool,
    badge: Option<&str>,
) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);

    let bg = if active {
        ACCENT_EMBER.gamma_multiply(0.15)
    } else if response.hovered() {
        BG_HOVER.gamma_multiply(0.7)
    } else {
        Color32::TRANSPARENT
    };

    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    if active {
        let bar = Rect::from_min_size(
            Pos2::new(rect.min.x, rect.min.y + 6.0),
            Vec2::new(3.0, rect.height() - 12.0),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), ACCENT_EMBER);
    }

    let fg = if active || response.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    let icon_col = if active { ACCENT_EMBER } else { fg };

    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.min.x + 20.0, rect.center().y),
        Vec2::splat(17.0),
    );
    draw_icon(ui.painter(), icon_rect, icon, icon_col);

    let font = egui::FontId::proportional(13.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    ui.painter().galley(
        Pos2::new(rect.min.x + 38.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );

    if let Some(badge_text) = badge {
        let badge_galley = ui.painter().layout_no_wrap(
            badge_text.to_owned(),
            egui::FontId::proportional(11.0),
            if active { ACCENT_EMBER } else { TEXT_MUTED },
        );
        let bw = badge_galley.size().x + 12.0;
        let bh = 18.0;
        let brect = Rect::from_min_size(
            Pos2::new(rect.max.x - bw - 8.0, rect.center().y - bh * 0.5),
            Vec2::new(bw, bh),
        );
        ui.painter().rect_filled(
            brect,
            CornerRadius::same(9),
            if active {
                ACCENT_EMBER.gamma_multiply(0.2)
            } else {
                BG_ELEVATED
            },
        );
        ui.painter().galley(
            Pos2::new(
                brect.center().x - badge_galley.size().x * 0.5,
                brect.center().y - badge_galley.size().y * 0.5,
            ),
            badge_galley,
            if active { ACCENT_EMBER } else { TEXT_MUTED },
        );
    }

    response
}

pub fn empty_state_card(ui: &mut Ui, icon: Icon, title: &str, subtitle: &str) {
    ui.add_space(24.0);
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.vertical_centered(|ui| {
            ui.add_space(16.0);
            paint_icon(ui, icon, 34.0, TEXT_MUTED);
            ui.add_space(8.0);
            ui.label(RichText::new(title).size(16.0).strong().color(TEXT_PRIMARY));
            ui.add_space(4.0);
            ui.label(RichText::new(subtitle).color(TEXT_SECONDARY));
            ui.add_space(16.0);
        });
    });
}

pub fn search_input(ui: &mut Ui, value: &mut String, hint: &str, width: f32) {
    Frame::new()
        .fill(BG_CANVAS)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                paint_icon(ui, Icon::Search, 14.0, TEXT_MUTED);
                ui.add(
                    egui::TextEdit::singleline(value)
                        .frame(Frame::NONE)
                        .hint_text(hint)
                        .desired_width((width - 44.0).max(80.0)),
                );
                if !value.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::click());
                        draw_icon(ui.painter(), r, Icon::Close, TEXT_MUTED);
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            value.clear();
                        }
                    });
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_columns_rects_stay_within_bounds_and_non_overlapping() {
        let row = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(600.0, 30.0));
        let specs = [
            ColSpec::Flex(120.0),
            ColSpec::Fixed(90.0),
            ColSpec::Fixed(110.0),
            ColSpec::Fixed(100.0),
        ];
        let cols = table_columns_rects(row, &specs, 8.0);
        assert_eq!(cols.len(), 4);
        assert!((cols[0].width() - 276.0).abs() < 0.1);
        assert!((cols[1].width() - 90.0).abs() < 0.1);
        assert!((cols[2].width() - 110.0).abs() < 0.1);
        assert!((cols[3].width() - 100.0).abs() < 0.1);
        for w in cols.windows(2) {
            assert!(w[0].max.x <= w[1].min.x);
        }
        assert!(cols[3].max.x <= row.max.x + 0.01);
        assert!(table_columns_rects(row, &[], 8.0).is_empty());
    }
}
