//! Vue 5 : Activité d'écriture en direct (`cgroups v2`, `/proc/<pid>/io`, `fanotify`, fichiers ouverts supprimés).

use std::sync::mpsc;
use std::time::Instant;

use cendre_core::{OpenDeletedReport, format_bytes, format_rate, scan_open_deleted};
use cendre_helper::{FanotifyEventDto, HelperClient};
use cendre_sources::{LiveIoMonitor, LiveIoSnapshot};
use egui::{Align, Layout, Margin, RichText};

use crate::icons::{Icon, paint_icon};
use crate::theme::{
    ACCENT_EMBER, ACCENT_SKY, OK_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARN_YELLOW,
};
use crate::widgets::{
    card_frame, pill_badge, primary_button, secondary_button, subtle_card_frame, usage_bar,
};

struct LiveFanotifyPoll {
    helper_connected: bool,
    fanotify_enabled: bool,
    overflow_count: u64,
    events: Vec<FanotifyEventDto>,
    error: Option<String>,
}

pub struct LiveViewState {
    pub monitor: LiveIoMonitor,
    pub snapshot: LiveIoSnapshot,
    pub open_deleted: OpenDeletedReport,
    pub fanotify_events: Vec<FanotifyEventDto>,
    pub fanotify_stream_opted_in: bool,
    pub last_seq: u64,
    pub last_refresh: Option<Instant>,
    pub helper_connected: bool,
    pub fanotify_enabled: bool,
    pub overflow_count: u64,
    pub fanotify_error: Option<String>,
    pending_poll: Option<mpsc::Receiver<LiveFanotifyPoll>>,
}

impl Default for LiveViewState {
    fn default() -> Self {
        Self {
            monitor: LiveIoMonitor::new(),
            snapshot: LiveIoSnapshot::default(),
            open_deleted: OpenDeletedReport::default(),
            fanotify_events: Vec::new(),
            fanotify_stream_opted_in: false,
            last_seq: 0,
            last_refresh: None,
            helper_connected: false,
            fanotify_enabled: false,
            overflow_count: 0,
            fanotify_error: None,
            pending_poll: None,
        }
    }
}

impl LiveViewState {
    pub fn refresh_if_due(&mut self) {
        if let Some(rx) = &self.pending_poll
            && let Ok(res) = rx.try_recv()
        {
            self.helper_connected = res.helper_connected;
            self.fanotify_enabled = res.fanotify_enabled;
            self.overflow_count = res.overflow_count;
            self.fanotify_error = res.error;
            let mut events = res.events;
            for ev in &events {
                self.last_seq = self.last_seq.max(ev.seq);
            }
            self.fanotify_events.append(&mut events);
            if self.fanotify_events.len() > 100 {
                let drain = self.fanotify_events.len() - 100;
                self.fanotify_events.drain(0..drain);
            }
            self.pending_poll = None;
        }

        let due = self
            .last_refresh
            .is_none_or(|t| t.elapsed().as_millis() >= 1500);
        if !due {
            return;
        }
        self.snapshot = self.monitor.sample();
        self.open_deleted = scan_open_deleted();
        self.last_refresh = Some(Instant::now());

        if self.pending_poll.is_none() {
            let since = self.last_seq;
            let fetch_events = self.fanotify_stream_opted_in;
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let poll = match HelperClient::connect(false) {
                    Ok(client) => {
                        let (enabled, overflows) = client.fanotify_status().unwrap_or((false, 0));
                        let (events, error) = if fetch_events && enabled {
                            match client.recent_fanotify_events(since) {
                                Ok(ev) => (ev, None),
                                Err(e) => (Vec::new(), Some(e.to_string())),
                            }
                        } else {
                            (Vec::new(), None)
                        };
                        LiveFanotifyPoll {
                            helper_connected: true,
                            fanotify_enabled: enabled,
                            overflow_count: overflows,
                            events,
                            error,
                        }
                    }
                    Err(_) => LiveFanotifyPoll {
                        helper_connected: false,
                        fanotify_enabled: false,
                        overflow_count: 0,
                        events: Vec::new(),
                        error: None,
                    },
                };
                let _ = tx.send(poll);
            });
            self.pending_poll = Some(rx);
        }
    }
}

pub fn draw_live_view(ui: &mut egui::Ui, state: &mut LiveViewState) {
    state.refresh_if_due();

    card_frame().inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            paint_icon(ui, Icon::Live, 18.0, ACCENT_EMBER);
            ui.label(
                RichText::new("Écritures en direct")
                    .size(18.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);

            if state.helper_connected && state.fanotify_enabled {
                pill_badge(ui, "Démon fanotify actif", OK_GREEN);
                if state.overflow_count > 0 {
                    pill_badge(
                        ui,
                        &format!("{} overflow(s) : rescan conseillé", state.overflow_count),
                        WARN_YELLOW,
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !state.fanotify_stream_opted_in {
                        if primary_button(ui, "Afficher flux fanotify (Polkit)").clicked() {
                            state.fanotify_stream_opted_in = true;
                            state.last_refresh = None;
                        }
                    } else if secondary_button(ui, "Couper flux fanotify").clicked() {
                        state.fanotify_stream_opted_in = false;
                    }
                });
            } else {
                pill_badge(ui, "Fanotify inactif", TEXT_MUTED);
                ui.label(
                    RichText::new(
                        "Optionnel : CENDRE_FANOTIFY=1 dans /etc/cendre/helper.conf + systemctl enable --now cendre-helper",
                    )
                    .small()
                    .color(TEXT_SECONDARY),
                );
            }
        });
    });

    if let Some(err) = &state.fanotify_error {
        ui.add_space(6.0);
        ui.colored_label(WARN_YELLOW, format!("Flux fanotify : {err}"));
    }

    let max_cg_write = state
        .snapshot
        .cgroups
        .iter()
        .map(|c| c.write_bytes_per_sec)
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

    ui.add_space(10.0);
    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Débit par application (cgroups v2)")
                        .strong()
                        .color(TEXT_PRIMARY),
                );
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("live_cgroups_scroll")
                .max_height(240.0)
                .show(ui, |ui| {
                    if state.snapshot.cgroups.is_empty() {
                        ui.label(RichText::new("Aucun cgroup mesuré.").color(TEXT_MUTED));
                    }
                    for cg in state.snapshot.cgroups.iter().take(25) {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&cg.name).strong().color(TEXT_PRIMARY),
                                )
                                .truncate(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let col = if cg.write_bytes_per_sec > 0 {
                                    ACCENT_EMBER
                                } else {
                                    TEXT_MUTED
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "W {} | R {}",
                                        format_rate(cg.write_bytes_per_sec),
                                        format_rate(cg.read_bytes_per_sec)
                                    ))
                                    .monospace()
                                    .small()
                                    .color(col),
                                );
                                usage_bar(
                                    ui,
                                    cg.write_bytes_per_sec as f32 / max_cg_write,
                                    52.0,
                                    5.0,
                                    col,
                                );
                            });
                        });
                        ui.add_space(2.0);
                    }
                });
        });

        card_frame().show(&mut cols[1], |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Processus (/proc/<pid>/io)")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("live_procs_scroll")
                .max_height(240.0)
                .show(ui, |ui| {
                    if state.snapshot.procs.is_empty() {
                        ui.label(
                            RichText::new("Aucune écriture active détectée.").color(TEXT_MUTED),
                        );
                    }
                    for p in state.snapshot.procs.iter().take(25) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&p.comm).strong().color(TEXT_PRIMARY));
                            pill_badge(ui, &format!("PID {}", p.pid), TEXT_MUTED);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let col = if p.write_bytes_per_sec > 0 {
                                    ACCENT_EMBER
                                } else {
                                    TEXT_SECONDARY
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "W {} | {}",
                                        format_rate(p.write_bytes_per_sec),
                                        format_bytes(p.write_bytes_total)
                                    ))
                                    .monospace()
                                    .small()
                                    .color(col),
                                );
                                usage_bar(
                                    ui,
                                    p.write_bytes_per_sec as f32 / max_proc_write,
                                    48.0,
                                    5.0,
                                    col,
                                );
                            });
                        });
                        ui.add_space(2.0);
                    }
                });
        });
    });

    ui.add_space(10.0);
    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Flux d'événements fanotify")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("live_fanotify_scroll")
                .max_height(190.0)
                .show(ui, |ui| {
                    if state.fanotify_events.is_empty() {
                        ui.label(RichText::new("Aucun événement reçu.").color(TEXT_MUTED));
                    }
                    for ev in state.fanotify_events.iter().rev().take(30) {
                        subtle_card_frame()
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    pill_badge(ui, &ev.kind, ACCENT_SKY);
                                    ui.label(
                                        RichText::new(format!("{} ({})", ev.comm, ev.owner))
                                            .small()
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new(format!("-> {}", ev.path))
                                            .small()
                                            .monospace()
                                            .color(TEXT_SECONDARY),
                                    );
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
        });

        card_frame().show(&mut cols[1], |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Fichiers supprimés encore ouverts")
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    pill_badge(
                        ui,
                        &format_bytes(state.open_deleted.total_allocated_bytes),
                        if state.open_deleted.total_allocated_bytes > 0 {
                            WARN_YELLOW
                        } else {
                            TEXT_MUTED
                        },
                    );
                });
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("live_open_deleted_scroll")
                .max_height(190.0)
                .show(ui, |ui| {
                    if state.open_deleted.files.is_empty() {
                        ui.label(RichText::new("Aucun fichier fantôme détecté.").color(TEXT_MUTED));
                    }
                    for f in state.open_deleted.files.iter().take(25) {
                        subtle_card_frame()
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&f.comm).strong().color(TEXT_PRIMARY));
                                    pill_badge(ui, &format!("PID {}", f.pid), TEXT_MUTED);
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
                                                .strong()
                                                .color(WARN_YELLOW),
                                        );
                                    });
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
        });
    });
}
