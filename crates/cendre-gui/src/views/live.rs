//! Vue 5 : Tableau de bord plein écran d'activité d'écriture en direct.

use std::sync::mpsc;
use std::time::Instant;

use cendre_core::{OpenDeletedReport, format_bytes, format_rate, scan_open_deleted};
use cendre_helper::{FanotifyEventDto, HelperClient};
use cendre_sources::{LiveIoMonitor, LiveIoSnapshot};
use egui::{Align, CornerRadius, Layout, Margin, Rect, RichText, Sense, UiBuilder, Vec2};

use crate::icons::{Icon, paint_icon};
use crate::theme::{
    ACCENT_EMBER, ACCENT_SKY, BG_ELEVATED, BG_HOVER, OK_GREEN, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY, WARN_YELLOW,
};
use crate::widgets::{
    ColSpec, card_frame, copy_button, help_badge, kpi_card, pill_badge, primary_button,
    secondary_button, status_dot, subtle_card_frame, table_columns_rects, usage_bar,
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

    // En-tête compact et net
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                paint_icon(ui, Icon::Live, 18.0, ACCENT_EMBER);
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
                    RichText::new("Échantillonnage cgroups v2, /proc/<pid>/io et fichiers ouverts (1,5 s)")
                        .small()
                        .color(TEXT_SECONDARY),
                );
            });
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if state.helper_connected && state.fanotify_enabled {
                if !state.fanotify_stream_opted_in {
                    if primary_button(ui, "Activer flux fanotify").clicked() {
                        state.fanotify_stream_opted_in = true;
                        state.last_refresh = None;
                    }
                } else if secondary_button(ui, "Couper flux fanotify").clicked() {
                    state.fanotify_stream_opted_in = false;
                }
                if state.overflow_count > 0 {
                    pill_badge(
                        ui,
                        &format!("{} overflow(s)", state.overflow_count),
                        WARN_YELLOW,
                    );
                }
                pill_badge(ui, "Fanotify actif", OK_GREEN);
            } else {
                let _ = help_badge(
                    ui,
                    false,
                    "Surveillance fanotify (optionnelle)",
                    "Permet de capturer en temps réel les fichiers créés ou modifiés sur le disque avec le processus auteur.",
                    "Pour l'activer : passez CENDRE_FANOTIFY=1 dans /etc/cendre/helper.conf puis exécutez `sudo systemctl enable --now cendre-helper`.",
                    "Optionnel",
                    ACCENT_SKY,
                );
                pill_badge(ui, "Fanotify inactif", TEXT_MUTED);
            }
        });
    });

    if let Some(err) = &state.fanotify_error {
        ui.add_space(6.0);
        ui.colored_label(WARN_YELLOW, format!("Flux fanotify : {err}"));
    }

    // 4 KPI en haut
    ui.add_space(10.0);
    let total_write: u64 = state
        .snapshot
        .cgroups
        .iter()
        .map(|c| c.write_bytes_per_sec)
        .sum();
    let total_read: u64 = state
        .snapshot
        .cgroups
        .iter()
        .map(|c| c.read_bytes_per_sec)
        .sum();
    let active_cgroups = state
        .snapshot
        .cgroups
        .iter()
        .filter(|c| c.write_bytes_per_sec > 0 || c.read_bytes_per_sec > 0)
        .count();
    let active_procs = state
        .snapshot
        .procs
        .iter()
        .filter(|p| p.write_bytes_per_sec > 0)
        .count();

    ui.columns(4, |cols| {
        kpi_card(
            &mut cols[0],
            "Écriture globale",
            &format_rate(total_write),
            &format!("{active_cgroups} cgroup(s) actifs"),
            ACCENT_EMBER,
        );
        kpi_card(
            &mut cols[1],
            "Lecture globale",
            &format_rate(total_read),
            &format!("{} cgroups suivis", state.snapshot.cgroups.len()),
            ACCENT_SKY,
        );
        kpi_card(
            &mut cols[2],
            "Processus en écriture",
            &active_procs.to_string(),
            &format!("{} processus mesurés", state.snapshot.procs.len()),
            OK_GREEN,
        );
        let ghost_col = if state.open_deleted.total_allocated_bytes > 0 {
            WARN_YELLOW
        } else {
            TEXT_MUTED
        };
        kpi_card(
            &mut cols[3],
            "Fichiers fantômes",
            &format_bytes(state.open_deleted.total_allocated_bytes),
            &format!(
                "{} fichier(s) ouverts supprimés",
                state.open_deleted.files.len()
            ),
            ghost_col,
        );
    });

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
    let avail_h = ui.available_height().max(340.0);
    let top_h = ((avail_h - 10.0) * 0.57).max(190.0);
    let bot_h = (avail_h - top_h - 10.0).max(140.0);

    // Rangée haute : cgroups v2 + /proc/<pid>/io
    ui.columns(2, |cols| {
        draw_cgroups_card(&mut cols[0], state, max_cg_write, top_h);
        draw_procs_card(&mut cols[1], state, max_proc_write, top_h);
    });

    ui.add_space(10.0);
    // Rangée basse : fanotify + fichiers supprimés encore ouverts
    ui.columns(2, |cols| {
        draw_fanotify_card(&mut cols[0], state, bot_h);
        draw_open_deleted_card(&mut cols[1], state, bot_h);
    });
}

fn draw_cgroups_card(ui: &mut egui::Ui, state: &LiveViewState, max_cg_write: f32, height: f32) {
    const SPECS: [ColSpec; 3] = [
        ColSpec::Flex(120.0),
        ColSpec::Fixed(130.0),
        ColSpec::Fixed(86.0),
    ];

    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height((height - 24.0).max(150.0));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Débit par application (cgroups v2)")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    &format!("{} unités", state.snapshot.cgroups.len()),
                    TEXT_SECONDARY,
                );
            });
        });
        ui.add_space(6.0);

        let hdr_w = ui.available_width();
        let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(hdr_w, 24.0), Sense::hover());
        ui.painter()
            .rect_filled(hdr_rect, CornerRadius::same(5), BG_ELEVATED);
        let hdr_inner = Rect::from_min_max(
            hdr_rect.min + Vec2::new(8.0, 0.0),
            hdr_rect.max - Vec2::new(18.0, 0.0),
        );
        let hcols = table_columns_rects(hdr_inner, &SPECS, 8.0);
        if hcols.len() == 3 {
            paint_col_hdr(ui, hcols[0], Align::Min, "Application");
            paint_col_hdr(ui, hcols[1], Align::Max, "Écriture");
            paint_col_hdr(ui, hcols[2], Align::Max, "Lecture");
        }

        ui.add_space(4.0);
        let scroll_h = (height - 86.0).max(95.0);
        egui::ScrollArea::vertical()
            .id_salt("live_cgroups_scroll")
            .auto_shrink([false, false])
            .max_height(scroll_h)
            .show(ui, |ui| {
                if state.snapshot.cgroups.is_empty() {
                    ui.label(RichText::new("Aucun cgroup mesuré.").color(TEXT_MUTED));
                    return;
                }
                for (idx, cg) in state.snapshot.cgroups.iter().take(25).enumerate() {
                    let row_w = ui.available_width();
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, 26.0), Sense::hover());
                    if row_resp.hovered() {
                        ui.painter()
                            .rect_filled(row_rect, CornerRadius::same(5), BG_HOVER);
                    } else if idx % 2 == 1 {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(5),
                            BG_ELEVATED.gamma_multiply(0.36),
                        );
                    }

                    let cols =
                        table_columns_rects(row_rect.shrink2(Vec2::new(8.0, 2.0)), &SPECS, 8.0);
                    if cols.len() != 3 {
                        continue;
                    }
                    let mut c0 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[0])
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    c0.set_clip_rect(cols[0]);
                    c0.add(
                        egui::Label::new(RichText::new(&cg.name).strong().color(TEXT_PRIMARY))
                            .truncate(),
                    )
                    .on_hover_text(&cg.name);

                    let w_col = if cg.write_bytes_per_sec > 0 {
                        ACCENT_EMBER
                    } else {
                        TEXT_MUTED
                    };
                    let mut c1 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[1])
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    c1.set_clip_rect(cols[1]);
                    c1.label(
                        RichText::new(format_rate(cg.write_bytes_per_sec))
                            .monospace()
                            .small()
                            .color(w_col),
                    );
                    usage_bar(
                        &mut c1,
                        cg.write_bytes_per_sec as f32 / max_cg_write,
                        42.0,
                        5.0,
                        w_col,
                    );

                    let r_col = if cg.read_bytes_per_sec > 0 {
                        ACCENT_SKY
                    } else {
                        TEXT_MUTED
                    };
                    let mut c2 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[2])
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    c2.set_clip_rect(cols[2]);
                    c2.label(
                        RichText::new(format_rate(cg.read_bytes_per_sec))
                            .monospace()
                            .small()
                            .color(r_col),
                    );
                }
            });
    });
}

fn draw_procs_card(ui: &mut egui::Ui, state: &LiveViewState, max_proc_write: f32, height: f32) {
    const SPECS: [ColSpec; 4] = [
        ColSpec::Flex(110.0),
        ColSpec::Fixed(64.0),
        ColSpec::Fixed(122.0),
        ColSpec::Fixed(78.0),
    ];

    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height((height - 24.0).max(150.0));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Processus (/proc/<pid>/io)")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    &format!("{} actifs", state.snapshot.procs.len()),
                    TEXT_SECONDARY,
                );
            });
        });
        ui.add_space(6.0);

        let hdr_w = ui.available_width();
        let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(hdr_w, 24.0), Sense::hover());
        ui.painter()
            .rect_filled(hdr_rect, CornerRadius::same(5), BG_ELEVATED);
        let hdr_inner = Rect::from_min_max(
            hdr_rect.min + Vec2::new(8.0, 0.0),
            hdr_rect.max - Vec2::new(18.0, 0.0),
        );
        let hcols = table_columns_rects(hdr_inner, &SPECS, 8.0);
        if hcols.len() == 4 {
            paint_col_hdr(ui, hcols[0], Align::Min, "Processus");
            paint_col_hdr(ui, hcols[1], Align::Min, "PID");
            paint_col_hdr(ui, hcols[2], Align::Max, "Débit W");
            paint_col_hdr(ui, hcols[3], Align::Max, "Cumul");
        }

        ui.add_space(4.0);
        let scroll_h = (height - 86.0).max(95.0);
        egui::ScrollArea::vertical()
            .id_salt("live_procs_scroll")
            .auto_shrink([false, false])
            .max_height(scroll_h)
            .show(ui, |ui| {
                if state.snapshot.procs.is_empty() {
                    ui.label(RichText::new("Aucune écriture active détectée.").color(TEXT_MUTED));
                    return;
                }
                for (idx, p) in state.snapshot.procs.iter().take(25).enumerate() {
                    let row_w = ui.available_width();
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, 26.0), Sense::hover());
                    if row_resp.hovered() {
                        ui.painter()
                            .rect_filled(row_rect, CornerRadius::same(5), BG_HOVER);
                    } else if idx % 2 == 1 {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(5),
                            BG_ELEVATED.gamma_multiply(0.36),
                        );
                    }

                    let cols =
                        table_columns_rects(row_rect.shrink2(Vec2::new(8.0, 2.0)), &SPECS, 8.0);
                    if cols.len() != 4 {
                        continue;
                    }

                    let mut c0 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[0])
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    c0.set_clip_rect(cols[0]);
                    c0.add(
                        egui::Label::new(RichText::new(&p.comm).strong().color(TEXT_PRIMARY))
                            .truncate(),
                    );

                    let mut c1 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[1])
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    c1.set_clip_rect(cols[1]);
                    c1.label(
                        RichText::new(p.pid.to_string())
                            .monospace()
                            .small()
                            .color(TEXT_MUTED),
                    );

                    let col = if p.write_bytes_per_sec > 0 {
                        ACCENT_EMBER
                    } else {
                        TEXT_SECONDARY
                    };
                    let mut c2 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[2])
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    c2.set_clip_rect(cols[2]);
                    c2.label(
                        RichText::new(format_rate(p.write_bytes_per_sec))
                            .monospace()
                            .small()
                            .color(col),
                    );
                    usage_bar(
                        &mut c2,
                        p.write_bytes_per_sec as f32 / max_proc_write,
                        38.0,
                        5.0,
                        col,
                    );

                    let mut c3 = ui.new_child(
                        UiBuilder::new()
                            .max_rect(cols[3])
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    c3.set_clip_rect(cols[3]);
                    c3.label(
                        RichText::new(format_bytes(p.write_bytes_total))
                            .monospace()
                            .small()
                            .color(TEXT_SECONDARY),
                    );
                }
            });
    });
}

fn draw_fanotify_card(ui: &mut egui::Ui, state: &mut LiveViewState, height: f32) {
    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height((height - 24.0).max(120.0));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Flux d'événements fanotify")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if state.helper_connected && state.fanotify_enabled {
                    pill_badge(
                        ui,
                        &format!("{} événements", state.fanotify_events.len()),
                        ACCENT_SKY,
                    );
                } else {
                    pill_badge(ui, "Désactivé", TEXT_MUTED);
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        let scroll_h = (height - 74.0).max(80.0);
        if !(state.helper_connected && state.fanotify_enabled) {
            subtle_card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    paint_icon(ui, Icon::Shield, 18.0, TEXT_MUTED);
                    ui.label(
                        RichText::new("Démon fanotify inactif")
                            .strong()
                            .color(TEXT_SECONDARY),
                    );
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Le suivi par événement permet d'identifier immédiatement quel programme crée ou modifie chaque fichier.",
                    )
                    .small()
                    .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                let activate_cmd = "sudo systemctl enable --now cendre-helper";
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "CENDRE_FANOTIFY=true dans /etc/cendre/helper.conf puis : {activate_cmd}"
                        ))
                        .small()
                        .monospace()
                        .color(TEXT_SECONDARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        copy_button(ui, activate_cmd);
                    });
                });
            });
            return;
        }

        if !state.fanotify_stream_opted_in {
            subtle_card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(
                        "Le démon fanotify tourne en tâche de fond. Affichez le flux en direct (autorisation Polkit requise) :",
                    )
                    .small()
                    .color(TEXT_SECONDARY),
                );
                ui.add_space(8.0);
                if primary_button(ui, "Afficher flux fanotify (Polkit)").clicked() {
                    state.fanotify_stream_opted_in = true;
                    state.last_refresh = None;
                }
            });
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt("live_fanotify_scroll")
            .auto_shrink([false, false])
            .max_height(scroll_h)
            .show(ui, |ui| {
                if state.fanotify_events.is_empty() {
                    ui.label(RichText::new("En attente d'événements...").color(TEXT_MUTED));
                    return;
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
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("-> {}", ev.path))
                                            .small()
                                            .monospace()
                                            .color(TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&ev.path);
                            });
                        });
                    ui.add_space(4.0);
                }
            });
    });
}

fn draw_open_deleted_card(ui: &mut egui::Ui, state: &LiveViewState, height: f32) {
    card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height((height - 24.0).max(120.0));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Fichiers supprimés encore ouverts")
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            let _ = help_badge(
                ui,
                false,
                "Fichiers fantômes (/proc/*/fd)",
                "Fichiers déjà supprimés du système de fichiers, mais dont le descripteur reste ouvert par un processus actif : le noyau garde leurs blocs alloués sur le disque.",
                "Redémarrer ou fermer le processus indiqué libère immédiatement cet espace.",
                "Informatif",
                ACCENT_SKY,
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

        let scroll_h = (height - 74.0).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("live_open_deleted_scroll")
            .auto_shrink([false, false])
            .max_height(scroll_h)
            .show(ui, |ui| {
                if state.open_deleted.files.is_empty() {
                    subtle_card_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Aucun fichier fantôme détecté.")
                                .color(TEXT_SECONDARY),
                        );
                        ui.label(
                            RichText::new(
                                "Aucun processus ne retient actuellement d'espace sur des fichiers supprimés.",
                            )
                            .small()
                            .color(TEXT_MUTED),
                        );
                    });
                    return;
                }
                for (idx, f) in state.open_deleted.files.iter().take(25).enumerate() {
                    let row_w = ui.available_width();
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, 26.0), Sense::hover());
                    if row_resp.hovered() {
                        ui.painter()
                            .rect_filled(row_rect, CornerRadius::same(5), BG_HOVER);
                    } else if idx % 2 == 1 {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(5),
                            BG_ELEVATED.gamma_multiply(0.36),
                        );
                    }
                    let mut row_ui = ui.new_child(
                        UiBuilder::new()
                            .max_rect(row_rect.shrink2(Vec2::new(8.0, 2.0)))
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    row_ui.label(RichText::new(&f.comm).strong().color(TEXT_PRIMARY));
                    pill_badge(&mut row_ui, &format!("PID {}", f.pid), TEXT_MUTED);
                    row_ui
                        .add(
                            egui::Label::new(
                                RichText::new(&f.path)
                                    .monospace()
                                    .small()
                                    .color(TEXT_SECONDARY),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&f.path);
                    row_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format_bytes(f.allocated_bytes))
                                .monospace()
                                .small()
                                .strong()
                                .color(WARN_YELLOW),
                        );
                    });
                }
            });
    });
}

fn paint_col_hdr(ui: &mut egui::Ui, rect: Rect, align: Align, text: &str) {
    let layout = if align == Align::Max {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let mut cell = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    cell.set_clip_rect(rect);
    cell.label(RichText::new(text).small().strong().color(TEXT_MUTED));
}
