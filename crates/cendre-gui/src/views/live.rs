//! Vue 5 : Activité d'écriture en direct (`cgroups v2`, `/proc/<pid>/io`, `fanotify`, fichiers ouverts supprimés).

use std::sync::mpsc;
use std::time::Instant;

use cendre_core::{OpenDeletedReport, format_bytes, format_rate, scan_open_deleted};
use cendre_helper::{FanotifyEventDto, HelperClient};
use cendre_sources::{LiveIoMonitor, LiveIoSnapshot};
use egui::RichText;

use crate::theme::{ACCENT_EMBER, BG_PANEL, OK_GREEN, TEXT_MUTED, WARN_YELLOW};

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

    ui.horizontal(|ui| {
        ui.heading("Écritures en direct");
        ui.add_space(12.0);
        if state.helper_connected && state.fanotify_enabled {
            ui.colored_label(OK_GREEN, "Démon fanotify actif");
            if state.overflow_count > 0 {
                ui.colored_label(
                    WARN_YELLOW,
                    format!("({} overflow(s) : rescan conseillé)", state.overflow_count),
                );
            }
            if !state.fanotify_stream_opted_in {
                if ui.button("Afficher flux fanotify (Polkit)").clicked() {
                    state.fanotify_stream_opted_in = true;
                    state.last_refresh = None;
                }
            } else if ui.button("Couper flux fanotify").clicked() {
                state.fanotify_stream_opted_in = false;
            }
        } else {
            ui.label(
                RichText::new(
                    "Fanotify optionnel inactif (CENDRE_FANOTIFY=1 dans /etc/cendre/helper.conf + systemctl enable --now cendre-helper)",
                )
                .small()
                .color(TEXT_MUTED),
            );
        }
    });

    if let Some(err) = &state.fanotify_error {
        ui.colored_label(WARN_YELLOW, format!("Flux fanotify : {err}"));
    }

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
