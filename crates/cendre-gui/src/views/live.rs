//! Vue 5 : Activité d'écriture en direct (`cgroups v2`, `/proc/<pid>/io`, `fanotify`, fichiers ouverts supprimés).

use std::time::Instant;

use cendre_core::{OpenDeletedReport, format_bytes, format_rate, scan_open_deleted};
use cendre_helper::{FanotifyEventDto, HelperClient};
use cendre_sources::{LiveIoMonitor, LiveIoSnapshot};
use egui::RichText;

use crate::theme::{ACCENT_EMBER, BG_PANEL, OK_GREEN, TEXT_MUTED};

pub struct LiveViewState {
    pub monitor: LiveIoMonitor,
    pub snapshot: LiveIoSnapshot,
    pub open_deleted: OpenDeletedReport,
    pub fanotify_events: Vec<FanotifyEventDto>,
    pub last_seq: u64,
    pub last_refresh: Option<Instant>,
    pub helper_connected: bool,
}

impl Default for LiveViewState {
    fn default() -> Self {
        Self {
            monitor: LiveIoMonitor::new(),
            snapshot: LiveIoSnapshot::default(),
            open_deleted: OpenDeletedReport::default(),
            fanotify_events: Vec::new(),
            last_seq: 0,
            last_refresh: None,
            helper_connected: false,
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
        if let Ok(client) = HelperClient::connect(false) {
            self.helper_connected = true;
            if let Ok(mut events) = client.recent_fanotify_events(self.last_seq) {
                for ev in &events {
                    self.last_seq = self.last_seq.max(ev.seq);
                }
                self.fanotify_events.append(&mut events);
                if self.fanotify_events.len() > 100 {
                    let drain = self.fanotify_events.len() - 100;
                    self.fanotify_events.drain(0..drain);
                }
            }
        } else {
            self.helper_connected = false;
        }
        self.last_refresh = Some(Instant::now());
    }
}

pub fn draw_live_view(ui: &mut egui::Ui, state: &mut LiveViewState) {
    state.refresh_if_due();

    ui.horizontal(|ui| {
        ui.heading("Écritures en direct");
        ui.add_space(12.0);
        if state.helper_connected {
            ui.colored_label(OK_GREEN, "Démon fanotify connecté");
        } else {
            ui.label(
                RichText::new(
                    "Démon fanotify optionnel inactif (activer via : systemctl enable --now cendre-fanotify)",
                )
                .small()
                .color(TEXT_MUTED),
            );
        }
    });

    ui.add_space(8.0);
    ui.columns(2, |cols| {
        egui::Frame::group(cols[0].style())
            .fill(BG_PANEL)
            .show(&mut cols[0], |ui| {
                ui.strong("Débit par application (cgroups v2)");
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("live_cgroups_scroll")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for cg in state.snapshot.cgroups.iter().take(25) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&cg.name).strong());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "W: {} | R: {}",
                                                format_rate(cg.write_bytes_per_sec),
                                                format_rate(cg.read_bytes_per_sec)
                                            ))
                                            .color(
                                                if cg.write_bytes_per_sec > 0 {
                                                    ACCENT_EMBER
                                                } else {
                                                    TEXT_MUTED
                                                },
                                            ),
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
                ui.strong("Processus (/proc/<pid>/io)");
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("live_procs_scroll")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for p in state.snapshot.procs.iter().take(25) {
                            ui.horizontal(|ui| {
                                ui.label(format!("{} ({})", p.comm, p.pid));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(format!(
                                            "W: {} | cumul {}",
                                            format_rate(p.write_bytes_per_sec),
                                            format_bytes(p.write_bytes_total)
                                        ));
                                    },
                                );
                            });
                        }
                    });
            });
    });

    ui.add_space(8.0);
    ui.columns(2, |cols| {
        egui::Frame::group(cols[0].style())
            .fill(BG_PANEL)
            .show(&mut cols[0], |ui| {
                ui.strong("Flux d'événements fanotify");
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("live_fanotify_scroll")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        if state.fanotify_events.is_empty() {
                            ui.label(RichText::new("Aucun événement reçu.").color(TEXT_MUTED));
                        }
                        for ev in state.fanotify_events.iter().rev().take(30) {
                            ui.label(format!(
                                "[{}] {} ({}) → {}",
                                ev.kind, ev.comm, ev.owner, ev.path
                            ));
                        }
                    });
            });

        egui::Frame::group(cols[1].style())
            .fill(BG_PANEL)
            .show(&mut cols[1], |ui| {
                ui.strong(format!(
                    "Fichiers supprimés encore ouverts ({})",
                    format_bytes(state.open_deleted.total_allocated_bytes)
                ));
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("live_open_deleted_scroll")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        if state.open_deleted.files.is_empty() {
                            ui.label(
                                RichText::new("Aucun fichier fantôme détecté.").color(TEXT_MUTED),
                            );
                        }
                        for f in state.open_deleted.files.iter().take(25) {
                            ui.label(format!(
                                "{} (PID {}) — {} — {}",
                                f.comm,
                                f.pid,
                                format_bytes(f.allocated_bytes),
                                f.path
                            ));
                        }
                    });
            });
    });
}
