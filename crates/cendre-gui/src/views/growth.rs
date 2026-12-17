//! Vue 4 : Croissance entre scans (diff répertoires, diff propriétaires, courbe multi-séries).

use cendre_core::{format_bytes, format_signed_bytes};
use cendre_index::{GrowthSummary, ScanRecord};
use egui::{Color32, Pos2, RichText, Stroke, Vec2};

use crate::theme::{
    ACCENT_EMBER, BG_DARK, BG_PANEL, DANGER_RED, OK_GREEN, TEXT_MUTED, palette_color,
};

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

    ui.horizontal(|ui| {
        ui.heading("Croissance entre scans");
        ui.add_space(12.0);
        if let Some(sum) = &state.summary {
            let delta = sum.dir_diff.total_delta_allocated;
            let col = if delta > 0 { DANGER_RED } else { OK_GREEN };
            ui.label(
                RichText::new(format!("Delta global : {}", format_signed_bytes(delta)))
                    .strong()
                    .color(col),
            );
        }
    });

    if state.scans.len() < 2 {
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Au moins deux scans enregistrés sont nécessaires pour afficher la croissance.",
            )
            .color(TEXT_MUTED),
        );
        return None;
    }

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Comparer :");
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
        ui.label("→");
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

    ui.add_space(8.0);
    if !state.timeseries.is_empty() {
        draw_timeseries_chart(ui, &state.timeseries);
        ui.add_space(8.0);
    }

    if let Some(sum) = &state.summary {
        ui.columns(2, |cols| {
            egui::Frame::group(cols[0].style())
                .fill(BG_PANEL)
                .show(&mut cols[0], |ui| {
                    ui.strong("Par programme");
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("growth_owners_scroll")
                        .max_height(300.0)
                        .show(ui, |ui| {
                            for od in sum.owner_diffs.iter().take(40) {
                                ui.horizontal(|ui| {
                                    ui.label(&od.owner);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let col = if od.delta_allocated > 0 {
                                                DANGER_RED
                                            } else {
                                                OK_GREEN
                                            };
                                            ui.colored_label(
                                                col,
                                                format_signed_bytes(od.delta_allocated),
                                            );
                                        },
                                    );
                                });
                            }
                        });
                });

            egui::Frame::group(cols[1].style())
                .fill(BG_PANEL)
                .show(&mut cols[1], |ui| {
                    ui.strong("Par répertoire");
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("growth_dirs_scroll")
                        .max_height(300.0)
                        .show(ui, |ui| {
                            for dd in sum.dir_diff.entries.iter().take(40) {
                                ui.horizontal(|ui| {
                                    ui.label(&dd.path);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let col = if dd.delta_allocated > 0 {
                                                DANGER_RED
                                            } else {
                                                OK_GREEN
                                            };
                                            ui.colored_label(
                                                col,
                                                format_signed_bytes(dd.delta_allocated),
                                            );
                                        },
                                    );
                                });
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
    egui::Frame::group(ui.style())
        .fill(BG_PANEL)
        .show(ui, |ui| {
            ui.label(RichText::new("Évolution des principaux propriétaires").strong());
            let width = ui.available_width().max(300.0);
            let (_, painter) = ui.allocate_painter(Vec2::new(width, 140.0), egui::Sense::hover());
            let rect = painter.clip_rect().shrink(8.0);
            painter.rect_filled(rect, 4.0, BG_DARK);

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

            for (idx, (_, pts)) in series.iter().enumerate() {
                if pts.len() < 2 {
                    continue;
                }
                let col = palette_color(idx as u32);
                let screen_pts: Vec<Pos2> = pts
                    .iter()
                    .map(|&(t, y)| {
                        let x = rect.min.x + ((t - min_t) as f32 / span_t) * rect.width();
                        let y_norm = y as f32 / max_y as f32;
                        let py = rect.max.y - y_norm * (rect.height() - 10.0) - 5.0;
                        Pos2::new(x, py)
                    })
                    .collect();
                painter.add(egui::Shape::line(screen_pts, Stroke::new(2.0, col)));
            }

            ui.horizontal_wrapped(|ui| {
                for (idx, (name, pts)) in series.iter().enumerate() {
                    let last = pts.last().map(|p| p.1).unwrap_or(0);
                    ui.colored_label(
                        palette_color(idx as u32),
                        format!("● {name} ({})", format_bytes(last)),
                    );
                }
                let _ = ACCENT_EMBER;
                let _ = Color32::WHITE;
            });
        });
}
