//! Vue 5 : Activité d'écriture en direct (`libproc` macOS et fichiers supprimés ouverts via `lsof +L1`).

use std::time::Instant;

use adg_disk_core::{OpenDeletedReport, format_bytes, format_rate, scan_open_deleted};
use adg_disk_sources::{LiveIoMonitor, LiveIoSnapshot};
use egui::{Align, Layout, Margin, RichText};

use crate::icons::{Icon, paint_icon};
use crate::theme::{
    ACCENT, ACCENT_SKY, OK_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARN_YELLOW,
};
use crate::widgets::{
    ColSpec, card_frame, kpi_card, pill_badge, status_dot, subtle_card_frame, table_columns_rects,
    usage_bar,
};

pub struct LiveViewState {
    pub monitor: LiveIoMonitor,
    pub snapshot: LiveIoSnapshot,
    pub open_deleted: OpenDeletedReport,
    pub last_refresh: Option<Instant>,
}

impl Default for LiveViewState {
    fn default() -> Self {
        Self {
            monitor: LiveIoMonitor::new(),
            snapshot: LiveIoSnapshot::default(),
            open_deleted: OpenDeletedReport::default(),
            last_refresh: None,
        }
    }
}

impl LiveViewState {
    pub fn refresh_if_due(&mut self) {
        let due = self
            .last_refresh
            .is_none_or(|t| t.elapsed().as_millis() >= 1500);
        if !due {
            return;
        }
        self.snapshot = self.monitor.sample();
        self.open_deleted = scan_open_deleted();
        self.last_refresh = Some(Instant::now());
    }
}

pub fn draw_live_view(ui: &mut egui::Ui, state: &mut LiveViewState) {
    state.refresh_if_due();

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                paint_icon(ui, Icon::Live, 18.0, ACCENT);
                ui.label(
                    RichText::new("Écritures en direct")
                        .size(20.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
            });
            ui.horizontal(|ui| {
                status_dot(ui, OK_GREEN, 7.0);
                ui.label(
                    RichText::new(
                        "Échantillonnage libproc (proc_pid_rusage) et fichiers ouverts lsof +L1 (1,5 s)",
                    )
                    .small()
                    .color(TEXT_SECONDARY),
                );
            });
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            pill_badge(ui, "macOS libproc", OK_GREEN);
        });
    });

    ui.add_space(10.0);
    let total_write: u64 = state
        .snapshot
        .apps
        .iter()
        .map(|a| a.write_bytes_per_sec)
        .sum();
    let total_read: u64 = state
        .snapshot
        .apps
        .iter()
        .map(|a| a.read_bytes_per_sec)
        .sum();
    let active_apps = state
        .snapshot
        .apps
        .iter()
        .filter(|a| a.write_bytes_per_sec > 0 || a.read_bytes_per_sec > 0)
        .count();

    ui.columns(3, |cols| {
        kpi_card(
            &mut cols[0],
            "Écriture globale",
            &format_rate(total_write),
            &format!("{active_apps} application(s) active(s)"),
            ACCENT,
        );
        kpi_card(
            &mut cols[1],
            "Lecture globale",
            &format_rate(total_read),
            &format!("{} applications suivies", state.snapshot.apps.len()),
            ACCENT_SKY,
        );
        kpi_card(
            &mut cols[2],
            "Fichiers fantômes",
            &format_bytes(state.open_deleted.total_allocated_bytes),
            &format!("{} descripteurs ouverts", state.open_deleted.files.len()),
            if state.open_deleted.files.is_empty() {
                OK_GREEN
            } else {
                WARN_YELLOW
            },
        );
    });

    ui.add_space(10.0);
    let avail_h = ui.available_height().max(320.0);
    let top_h = (avail_h * 0.56).max(200.0);
    let bot_h = (avail_h - top_h - 10.0).max(140.0);

    let max_app_write = state
        .snapshot
        .apps
        .iter()
        .map(|a| a.write_bytes_per_sec)
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let max_proc_write = state
        .snapshot
        .procs
        .iter()
        .map(|p| p.write_bytes_per_sec)
        .max()
        .unwrap_or(1)
        .max(1) as f32;

    ui.columns(2, |cols| {
        draw_apps_card(&mut cols[0], state, max_app_write, top_h);
        draw_procs_card(&mut cols[1], state, max_proc_write, top_h);
    });

    ui.add_space(10.0);
    draw_open_deleted_card(ui, state, bot_h);
}

fn draw_apps_card(ui: &mut egui::Ui, state: &LiveViewState, max_write: f32, height: f32) {
    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(height);
        ui.set_max_height(height);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Débit par application (libproc)")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    &format!("{} apps", state.snapshot.apps.len()),
                    TEXT_SECONDARY,
                );
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("live_apps_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if state.snapshot.apps.is_empty() {
                    ui.label(
                        RichText::new("Aucune mesure I/O libproc disponible sur cette plateforme.")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    return;
                }
                let cols = [
                    ColSpec::Flex(1.0),
                    ColSpec::Fixed(92.0),
                    ColSpec::Fixed(92.0),
                ];
                for app in state.snapshot.apps.iter().take(25) {
                    subtle_card_frame()
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            let avail_w = ui.available_width();
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(avail_w, 20.0),
                                egui::Sense::hover(),
                            );
                            let rects = table_columns_rects(rect, &cols, 8.0);
                            ui.painter().text(
                                rects[0].left_center(),
                                egui::Align2::LEFT_CENTER,
                                format!("{} ({})", app.name, app.process_count),
                                egui::FontId::proportional(12.5),
                                TEXT_PRIMARY,
                            );
                            ui.painter().text(
                                rects[1].right_center(),
                                egui::Align2::RIGHT_CENTER,
                                format!("W {}", format_rate(app.write_bytes_per_sec)),
                                egui::FontId::monospace(11.0),
                                ACCENT,
                            );
                            ui.painter().text(
                                rects[2].right_center(),
                                egui::Align2::RIGHT_CENTER,
                                format!("R {}", format_rate(app.read_bytes_per_sec)),
                                egui::FontId::monospace(11.0),
                                ACCENT_SKY,
                            );
                            let ratio =
                                (app.write_bytes_per_sec as f32 / max_write).clamp(0.0, 1.0);
                            usage_bar(ui, ratio, avail_w, 3.0, ACCENT);
                        });
                    ui.add_space(4.0);
                }
            });
    });
}

fn draw_procs_card(ui: &mut egui::Ui, state: &LiveViewState, max_write: f32, height: f32) {
    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(height);
        ui.set_max_height(height);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Débit par processus")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    &format!("{} procs", state.snapshot.procs.len()),
                    TEXT_SECONDARY,
                );
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("live_procs_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if state.snapshot.procs.is_empty() {
                    ui.label(
                        RichText::new("Aucun processus avec activité disque détecté.")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    return;
                }
                let cols = [
                    ColSpec::Flex(1.0),
                    ColSpec::Fixed(92.0),
                    ColSpec::Fixed(92.0),
                ];
                for pr in state.snapshot.procs.iter().take(25) {
                    subtle_card_frame()
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            let avail_w = ui.available_width();
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(avail_w, 20.0),
                                egui::Sense::hover(),
                            );
                            let rects = table_columns_rects(rect, &cols, 8.0);
                            ui.painter().text(
                                rects[0].left_center(),
                                egui::Align2::LEFT_CENTER,
                                format!("{} (PID {})", pr.comm, pr.pid),
                                egui::FontId::proportional(12.5),
                                TEXT_PRIMARY,
                            );
                            ui.painter().text(
                                rects[1].right_center(),
                                egui::Align2::RIGHT_CENTER,
                                format!("W {}", format_rate(pr.write_bytes_per_sec)),
                                egui::FontId::monospace(11.0),
                                ACCENT,
                            );
                            ui.painter().text(
                                rects[2].right_center(),
                                egui::Align2::RIGHT_CENTER,
                                format!("R {}", format_rate(pr.read_bytes_per_sec)),
                                egui::FontId::monospace(11.0),
                                ACCENT_SKY,
                            );
                            let ratio = (pr.write_bytes_per_sec as f32 / max_write).clamp(0.0, 1.0);
                            usage_bar(ui, ratio, avail_w, 3.0, ACCENT_SKY);
                        });
                    ui.add_space(4.0);
                }
            });
    });
}

fn draw_open_deleted_card(ui: &mut egui::Ui, state: &LiveViewState, height: f32) {
    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(height);
        ui.set_max_height(height);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Fichiers supprimés encore ouverts (lsof +L1)")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    &format_bytes(state.open_deleted.total_allocated_bytes),
                    if state.open_deleted.files.is_empty() {
                        OK_GREEN
                    } else {
                        WARN_YELLOW
                    },
                );
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("live_open_deleted_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if state.open_deleted.files.is_empty() {
                    ui.label(
                        RichText::new("Aucun fichier supprimé maintenu ouvert.")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    return;
                }
                for f in state.open_deleted.files.iter().take(40) {
                    ui.horizontal(|ui| {
                        pill_badge(ui, &format!("PID {}", f.pid), WARN_YELLOW);
                        ui.label(RichText::new(&f.comm).strong().small().color(TEXT_PRIMARY));
                        ui.label(
                            RichText::new(&f.path)
                                .monospace()
                                .small()
                                .color(TEXT_SECONDARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_bytes(f.allocated_bytes))
                                    .monospace()
                                    .small()
                                    .color(WARN_YELLOW),
                            );
                        });
                    });
                    ui.add_space(3.0);
                }
            });
    });
}
