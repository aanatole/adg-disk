//! Vue 4 : Croissance entre scans (diff répertoires, diff propriétaires, courbe multi-séries).

use cendre_core::{format_bytes, format_signed_bytes};
use cendre_index::{GrowthSummary, ScanRecord};
use egui::{Align, CornerRadius, Layout, Margin, Pos2, Rect, RichText, Stroke, StrokeKind, Vec2};

use crate::icons::{Icon, paint_icon};
use crate::theme::{
    ACCENT_EMBER, ACCENT_SKY, BG_CANVAS, BORDER_SUBTLE, DANGER_RED, OK_GREEN, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY, palette_color,
};
use crate::widgets::{card_frame, empty_state_card, kpi_card, pill_badge, status_dot};

#[derive(Default)]
pub struct GrowthViewState {
    pub scans: Vec<ScanRecord>,
    pub selected_old_idx: usize,
    pub selected_new_idx: usize,
    pub summary: Option<GrowthSummary>,
    pub timeseries: Vec<(String, Vec<(i64, u64)>)>,
}

pub fn draw_growth_view(ui: &mut egui::Ui, state: &mut GrowthViewState) -> Option<(u64, u64)> {
    let mut reload_pair = None;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(
            RichText::new("Croissance entre scans")
                .size(20.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.label(
            RichText::new("Comparaison historique redb par propriétaire et par répertoire")
                .small()
                .color(TEXT_SECONDARY),
        );
    });

    if state.scans.len() < 2 {
        empty_state_card(
            ui,
            Icon::Growth,
            "Historique insuffisant",
            "Au moins deux scans enregistrés sont nécessaires pour calculer la croissance.",
        );
        return None;
    }

    ui.add_space(10.0);

    if let Some(sum) = &state.summary {
        let delta = sum.dir_diff.total_delta_allocated;
        let delta_col = if delta > 0 { DANGER_RED } else { OK_GREEN };
        let old_scan = &state.scans[state.selected_old_idx];
        let new_scan = &state.scans[state.selected_new_idx];

        ui.columns(3, |cols| {
            kpi_card(
                &mut cols[0],
                "Delta global",
                &format_signed_bytes(delta),
                if delta > 0 {
                    "Augmentation sur la période"
                } else {
                    "Espace libéré sur la période"
                },
                delta_col,
            );
            kpi_card(
                &mut cols[1],
                "Scan récent",
                &format_bytes(new_scan.total_allocated),
                &format!("Scan #{}", new_scan.scan_id),
                ACCENT_EMBER,
            );
            kpi_card(
                &mut cols[2],
                "Scan de référence",
                &format_bytes(old_scan.total_allocated),
                &format!("Scan #{}", old_scan.scan_id),
                ACCENT_SKY,
            );
        });
        ui.add_space(10.0);
    }

    // Barre de sélection des scans
    card_frame()
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Comparer")
                        .small()
                        .strong()
                        .color(TEXT_SECONDARY),
                );
                egui::ComboBox::from_id_salt("growth_old")
                    .selected_text(scan_label(&state.scans[state.selected_old_idx]))
                    .show_ui(ui, |ui| {
                        for (i, s) in state.scans.iter().enumerate() {
                            if ui
                                .selectable_value(&mut state.selected_old_idx, i, scan_label(s))
                                .changed()
                            {
                                reload_pair = Some((
                                    state.scans[state.selected_old_idx].scan_id,
                                    state.scans[state.selected_new_idx].scan_id,
                                ));
                            }
                        }
                    });
                paint_icon(ui, Icon::ChevronRight, 14.0, TEXT_MUTED);
                egui::ComboBox::from_id_salt("growth_new")
                    .selected_text(scan_label(&state.scans[state.selected_new_idx]))
                    .show_ui(ui, |ui| {
                        for (i, s) in state.scans.iter().enumerate() {
                            if ui
                                .selectable_value(&mut state.selected_new_idx, i, scan_label(s))
                                .changed()
                            {
                                reload_pair = Some((
                                    state.scans[state.selected_old_idx].scan_id,
                                    state.scans[state.selected_new_idx].scan_id,
                                ));
                            }
                        }
                    });
            });
        });

    ui.add_space(10.0);
    if !state.timeseries.is_empty() {
        draw_timeseries_chart(ui, &state.timeseries);
        ui.add_space(10.0);
    }

    if let Some(sum) = &state.summary {
        ui.columns(2, |cols| {
            card_frame().show(&mut cols[0], |ui| {
                ui.label(RichText::new("Par programme").strong().color(TEXT_PRIMARY));
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("growth_owners_scroll")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for od in sum.owner_diffs.iter().take(40) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&od.owner).color(TEXT_PRIMARY));
                                if let Some(layer) = od.layer {
                                    ui.label(
                                        RichText::new(layer.label_fr()).small().color(TEXT_MUTED),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let col = if od.delta_allocated > 0 {
                                        DANGER_RED
                                    } else {
                                        OK_GREEN
                                    };
                                    pill_badge(ui, &format_signed_bytes(od.delta_allocated), col);
                                });
                            });
                            ui.add_space(2.0);
                        }
                    });
            });

            card_frame().show(&mut cols[1], |ui| {
                ui.label(RichText::new("Par répertoire").strong().color(TEXT_PRIMARY));
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("growth_dirs_scroll")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for dd in sum.dir_diff.entries.iter().take(40) {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&dd.path)
                                            .monospace()
                                            .small()
                                            .color(TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let col = if dd.delta_allocated > 0 {
                                        DANGER_RED
                                    } else {
                                        OK_GREEN
                                    };
                                    pill_badge(ui, &format_signed_bytes(dd.delta_allocated), col);
                                });
                            });
                            ui.add_space(2.0);
                        }
                    });
            });
        });
    }

    reload_pair
}

fn scan_label(s: &ScanRecord) -> String {
    let dt = chrono::DateTime::from_timestamp(s.timestamp, 0)
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| s.timestamp.to_string());
    format!(
        "#{} ({dt}) — {}",
        s.scan_id,
        format_bytes(s.total_allocated)
    )
}

fn draw_timeseries_chart(ui: &mut egui::Ui, series: &[(String, Vec<(i64, u64)>)]) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Évolution des principaux propriétaires")
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(8.0);

        let width = ui.available_width().max(300.0);
        let (response, painter) =
            ui.allocate_painter(Vec2::new(width, 190.0), egui::Sense::hover());
        let outer = response.rect;

        painter.rect_filled(outer, CornerRadius::same(8), BG_CANVAS);
        painter.rect_stroke(
            outer,
            CornerRadius::same(8),
            Stroke::new(1.0, BORDER_SUBTLE),
            StrokeKind::Inside,
        );

        let gutter_left = 74.0;
        let plot = Rect::from_min_max(
            Pos2::new(outer.min.x + gutter_left, outer.min.y + 14.0),
            Pos2::new(outer.max.x - 16.0, outer.max.y - 14.0),
        );

        let mut min_t = i64::MAX;
        let mut max_t = i64::MIN;
        let mut max_y = 1u64;
        for (_, pts) in series {
            for &(t, y) in pts {
                min_t = min_t.min(t);
                max_t = max_t.max(t);
                max_y = max_y.max(y);
            }
        }
        let span_t = (max_t - min_t).max(1) as f32;

        // Grille horizontale + graduations Y
        for step in 0..=2 {
            let frac = step as f32 / 2.0;
            let py = plot.max.y - frac * plot.height();
            painter.line_segment(
                [Pos2::new(plot.min.x, py), Pos2::new(plot.max.x, py)],
                Stroke::new(1.0, BORDER_SUBTLE),
            );
            let val = ((max_y as f64) * frac as f64) as u64;
            painter.text(
                Pos2::new(plot.min.x - 8.0, py),
                egui::Align2::RIGHT_CENTER,
                format_bytes(val),
                egui::FontId::monospace(10.5),
                TEXT_MUTED,
            );
        }

        let hover_x = response
            .hover_pos()
            .filter(|p| plot.contains(*p))
            .map(|p| p.x);
        if let Some(hx) = hover_x {
            painter.line_segment(
                [Pos2::new(hx, plot.min.y), Pos2::new(hx, plot.max.y)],
                Stroke::new(1.0, TEXT_MUTED),
            );
        }

        let mut hover_lines: Vec<String> = Vec::new();
        for (idx, (name, pts)) in series.iter().enumerate() {
            if pts.len() < 2 {
                continue;
            }
            let col = palette_color(idx as u32);
            let screen_pts: Vec<Pos2> = pts
                .iter()
                .map(|&(t, y)| {
                    let x = plot.min.x + ((t - min_t) as f32 / span_t) * plot.width();
                    let y_norm = y as f32 / max_y as f32;
                    let py = plot.max.y - y_norm * plot.height();
                    Pos2::new(x, py)
                })
                .collect();
            painter.add(egui::Shape::line(screen_pts.clone(), Stroke::new(2.2, col)));
            for &pt in &screen_pts {
                painter.circle_filled(pt, 3.0, col);
            }

            if let Some(hx) = hover_x
                && let Some((best_i, _)) = screen_pts
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| (a.x - hx).abs().total_cmp(&(b.x - hx).abs()))
            {
                let val = pts[best_i].1;
                hover_lines.push(format!("{name} : {}", format_bytes(val)));
            }
        }

        if !hover_lines.is_empty() {
            response.on_hover_text(hover_lines.join("\n"));
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for (idx, (name, pts)) in series.iter().enumerate() {
                let last = pts.last().map(|p| p.1).unwrap_or(0);
                let col = palette_color(idx as u32);
                status_dot(ui, col, 8.0);
                ui.label(
                    RichText::new(format!("{name} ({})", format_bytes(last)))
                        .small()
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(8.0);
            }
        });
    });
}
