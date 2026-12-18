//! État principal et boucle d'interface `CendreApp`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use cendre_core::{NodeId, ScanOptions, ScanProgress, ScanTree, format_bytes, scan};
use cendre_helper::{HelperClient, execute_via_pkexec};
use cendre_index::{
    HistoryStore, IndexPaths, load_attribution_cache, load_observed_creators_for_uid,
    load_pacman_db_smart, load_snapshot, save_attribution_cache, save_snapshot,
};
use cendre_sources::{
    ActionLog, ActionLogEntry, AttributionReport, CleanupActionId, CleanupRequest, DetectorContext,
    DryRunResult, ExecutionResult, PacmanDb, SafetyLevel, SourceFinding, SystemCommandRunner,
    XdgResolver, attribute_tree, execute_action, run_all_detectors, simulate_action,
};
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, RichText, Sense, Stroke, Vec2,
};

use crate::icons::{Icon, draw_flame_logo, draw_icon, paint_icon};
use crate::theme::{
    ACCENT_EMBER, BG_CANVAS, BG_ELEVATED, BG_SIDEBAR, BORDER_SUBTLE, DANGER_RED, OK_GREEN,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARN_YELLOW, apply_cendre_theme,
};
use crate::views::growth::{GrowthViewState, draw_growth_view};
use crate::views::live::{LiveViewState, draw_live_view};
use crate::views::programs::{ProgramsViewState, draw_programs_view};
use crate::views::sources::{SourcesViewState, draw_sources_view};
use crate::views::tree::{TreeViewState, draw_tree_view};
use crate::widgets::{
    card_frame, copy_button, danger_button, danger_icon_button, modal_frame, pill_badge,
    primary_button, primary_icon_button, secondary_button, sidebar_nav_item, status_dot,
    subtle_card_frame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Sources,
    Programs,
    Tree,
    Growth,
    Live,
}

struct ScanCompleted {
    tree: Result<ScanTree, String>,
    findings: Vec<SourceFinding>,
    report: Option<AttributionReport>,
    pacman_db: Arc<PacmanDb>,
}

struct ScanHandle {
    progress: Arc<ScanProgress>,
    rx: mpsc::Receiver<ScanCompleted>,
}

enum CleanupModalState {
    Simulating {
        title: String,
        rx: mpsc::Receiver<Result<(CleanupRequest, DryRunResult), String>>,
    },
    Ready {
        request: CleanupRequest,
        dry_run: Box<DryRunResult>,
        permanent_override: bool,
        status_message: Option<String>,
        executing: Option<mpsc::Receiver<Result<ExecutionResult, String>>>,
    },
}

pub struct CendreApp {
    root_input: String,
    active_tab: ActiveTab,
    tree: Option<ScanTree>,
    findings: Vec<SourceFinding>,
    attribution: Option<AttributionReport>,
    pacman_db: Arc<PacmanDb>,
    last_error: Option<String>,
    last_cleanup_notice: Option<(String, u64)>,
    scan_handle: Option<ScanHandle>,
    index_paths: IndexPaths,
    helper_available: bool,
    helper_probe_rx: Option<mpsc::Receiver<bool>>,
    show_action_log: bool,
    recent_logs: Vec<ActionLogEntry>,
    cleanup_modal: Option<CleanupModalState>,
    sources_state: SourcesViewState,
    programs_state: ProgramsViewState,
    tree_state: TreeViewState,
    growth_state: GrowthViewState,
    live_state: LiveViewState,
}

impl CendreApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        apply_cendre_theme(&cc.egui_ctx);
        let default_root = initial_path
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));

        let index_paths = IndexPaths::default_user();
        let recent_logs = ActionLog::default_user().read_recent(30);

        let (helper_tx, helper_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = helper_tx.send(HelperClient::is_system_available());
        });

        let mut app = Self {
            root_input: default_root.to_string_lossy().into_owned(),
            active_tab: ActiveTab::Sources,
            tree: None,
            findings: Vec::new(),
            attribution: None,
            pacman_db: Arc::new(PacmanDb::default()),
            last_error: None,
            last_cleanup_notice: None,
            scan_handle: None,
            index_paths,
            helper_available: false,
            helper_probe_rx: Some(helper_rx),
            show_action_log: false,
            recent_logs,
            cleanup_modal: None,
            sources_state: SourcesViewState::default(),
            programs_state: ProgramsViewState::default(),
            tree_state: TreeViewState::default(),
            growth_state: GrowthViewState::default(),
            live_state: LiveViewState::default(),
        };

        app.try_load_cached(&default_root);
        app.refresh_growth_state(&default_root);
        app.start_scan();
        app
    }

    fn try_load_cached(&mut self, root: &PathBuf) {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let snap_path = self.index_paths.snapshot_path_for(&canonical);
        if snap_path.exists()
            && let Ok(tree) = load_snapshot(&snap_path)
        {
            self.tree = Some(tree);
        }
        let attr_path = self.index_paths.attribution_path_for(&canonical);
        if attr_path.exists()
            && let Ok(attr) = load_attribution_cache(&attr_path)
        {
            self.attribution = Some(attr);
        }
    }

    fn refresh_growth_state(&mut self, root: &PathBuf) {
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let Ok(history) = HistoryStore::open(&self.index_paths.history_db_path) else {
            return;
        };
        if let Ok(scans) = history.list_scans(Some(&canonical)) {
            self.growth_state.scans = scans;
            if self.growth_state.scans.len() >= 2 {
                let len = self.growth_state.scans.len();
                self.growth_state.selected_old_idx = len - 2;
                self.growth_state.selected_new_idx = len - 1;
                let old_id = self.growth_state.scans[len - 2].scan_id;
                let new_id = self.growth_state.scans[len - 1].scan_id;
                if let Ok(sum) = history.growth_between(old_id, new_id) {
                    self.programs_state.growth_by_owner = sum
                        .owner_diffs
                        .iter()
                        .map(|d| (d.owner.clone(), d.delta_allocated))
                        .collect();
                    self.growth_state.summary = Some(sum);
                }
            }
        }
        if let Ok(ts) = history.top_owners_timeseries(Some(&canonical), 6) {
            self.growth_state.timeseries = ts;
        }
    }

    fn start_scan(&mut self) {
        if self.scan_handle.is_some() {
            return;
        }
        let path = PathBuf::from(self.root_input.trim());
        let progress = Arc::new(ScanProgress::default());
        let progress_bg = Arc::clone(&progress);
        let idx_paths = self.index_paths.clone();
        let (tx, rx) = mpsc::channel();

        std::thread::spawn(move || {
            let opts = ScanOptions::new(path.clone());
            let pacman = Arc::new(load_pacman_db_smart(&idx_paths));
            let runner = SystemCommandRunner;
            let res = scan(&opts, Some(&progress_bg));
            match res {
                Ok(mut tree) => {
                    let ctx = DetectorContext::system(
                        tree.root_path.clone(),
                        &pacman,
                        Some(&tree),
                        &runner,
                    );
                    let findings = run_all_detectors(&ctx);
                    let home = ctx.home.clone();
                    let xdg = XdgResolver::load(&home, &pacman);
                    let uid = unsafe { libc::getuid() };
                    let observed = load_observed_creators_for_uid(&idx_paths, uid);
                    let report = attribute_tree(&mut tree, &pacman, &findings, &xdg, &observed);

                    if !progress_bg.is_cancelled() {
                        let _ = save_snapshot(&tree, &idx_paths.snapshot_path_for(&tree.root_path));
                        let _ = save_attribution_cache(
                            &report,
                            &idx_paths.attribution_path_for(&tree.root_path),
                        );
                        if let Ok(history) = HistoryStore::open(&idx_paths.history_db_path) {
                            let _ = history.record_scan(&tree, &report, 4);
                        }
                    }

                    let _ = tx.send(ScanCompleted {
                        tree: Ok(tree),
                        findings,
                        report: Some(report),
                        pacman_db: pacman,
                    });
                }
                Err(err) => {
                    let ctx = DetectorContext::system(path, &pacman, None, &runner);
                    let findings = run_all_detectors(&ctx);
                    let _ = tx.send(ScanCompleted {
                        tree: Err(err.to_string()),
                        findings,
                        report: None,
                        pacman_db: pacman,
                    });
                }
            }
        });

        self.scan_handle = Some(ScanHandle { progress, rx });
    }

    fn probe_helper(&mut self) {
        if self.helper_probe_rx.is_some() {
            return;
        }
        let (helper_tx, helper_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = helper_tx.send(HelperClient::is_system_available());
        });
        self.helper_probe_rx = Some(helper_rx);
    }

    fn apply_local_cleanup_update(&mut self, req: &CleanupRequest, res: &ExecutionResult) {
        if let Some(target_path) = &req.path {
            if let Some(tree) = &self.tree {
                self.tree_state
                    .marked_nodes
                    .retain(|&nid| tree.node_path(nid) != *target_path);
            }
            for finding in &mut self.findings {
                let mut removed_bytes = 0u64;
                finding.items.retain(|item| {
                    if item.path.as_ref() == Some(target_path) {
                        removed_bytes = removed_bytes.saturating_add(item.allocated_bytes);
                        false
                    } else {
                        true
                    }
                });
                finding.paths.retain(|p| p != target_path);
                if removed_bytes > 0 {
                    finding.allocated_bytes = finding.allocated_bytes.saturating_sub(removed_bytes);
                    finding.apparent_bytes = finding.apparent_bytes.saturating_sub(removed_bytes);
                }
            }
            self.findings
                .retain(|f| f.allocated_bytes > 0 || !f.items.is_empty());
        } else {
            for finding in &mut self.findings {
                if finding.action_id.as_deref() == Some(req.action_id.as_str()) {
                    let delta = res.bytes_freed.min(finding.allocated_bytes);
                    finding.allocated_bytes = finding.allocated_bytes.saturating_sub(delta);
                    finding.apparent_bytes = finding.apparent_bytes.saturating_sub(delta);
                }
            }
        }
        self.last_cleanup_notice = Some((res.message.clone(), res.bytes_freed));
    }

    fn open_cleanup_modal(&mut self, mut req: CleanupRequest) {
        if CleanupActionId::parse(&req.action_id).is_some_and(|id| id.allowed_in_root_helper()) {
            req.path = None;
        }
        let title = req.action_id.clone();
        let pacman = Arc::clone(&self.pacman_db);
        let idx_paths = self.index_paths.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let db = if pacman.is_empty() {
                load_pacman_db_smart(&idx_paths)
            } else {
                (*pacman).clone()
            };
            let res = simulate_action(&req, &db)
                .map(|dry| (req, dry))
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(res);
        });
        self.cleanup_modal = Some(CleanupModalState::Simulating { title, rx });
    }

    fn draw_cleanup_modal(&mut self, ctx: &egui::Context) {
        let Some(state) = self.cleanup_modal.take() else {
            return;
        };

        // Voile d'assombrissement derrière la fenêtre modale
        let screen_rect = ctx.content_rect();
        egui::Area::new(egui::Id::unique("cendre_modal_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen_rect.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen_rect.size(), Sense::click());
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(6, 8, 12, 175),
                );
            });

        let mut next_state: Option<CleanupModalState> = None;

        match state {
            CleanupModalState::Simulating { title, rx } => {
                if let Ok(res) = rx.try_recv() {
                    match res {
                        Ok((request, dry_run)) => {
                            next_state = Some(CleanupModalState::Ready {
                                permanent_override: request.permanent,
                                request,
                                dry_run: Box::new(dry_run),
                                status_message: None,
                                executing: None,
                            });
                        }
                        Err(err) => {
                            self.last_error = Some(err);
                        }
                    }
                    ctx.request_repaint();
                } else {
                    let mut keep = true;
                    egui::Window::new(format!("Simulation — {title}"))
                        .id(egui::Id::unique("cendre_cleanup_sim_modal"))
                        .order(egui::Order::Foreground)
                        .title_bar(false)
                        .collapsible(false)
                        .resizable(false)
                        .frame(modal_frame(None))
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            ui.set_min_width(360.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.add_space(4.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(format!("Simulation : {title}"))
                                            .size(16.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new("Calcul de la commande et du gain estimé...")
                                            .small()
                                            .color(TEXT_SECONDARY),
                                    );
                                });
                            });
                            ui.add_space(14.0);
                            ui.separator();
                            ui.add_space(10.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if secondary_button(ui, "Annuler").clicked() {
                                    keep = false;
                                }
                            });
                        });
                    if keep {
                        next_state = Some(CleanupModalState::Simulating { title, rx });
                        ctx.request_repaint_after(Duration::from_millis(80));
                    }
                }
            }
            CleanupModalState::Ready {
                mut request,
                dry_run,
                mut permanent_override,
                mut status_message,
                mut executing,
            } => {
                let mut keep_open = true;
                if let Some(rx) = &executing {
                    if let Ok(res) = rx.try_recv() {
                        executing = None;
                        match res {
                            Ok(exec_res) => {
                                self.recent_logs = ActionLog::default_user().read_recent(30);
                                self.tree_state.trash_feedback = Some(exec_res.message.clone());
                                self.apply_local_cleanup_update(&request, &exec_res);
                                self.probe_helper();
                                keep_open = false;
                            }
                            Err(err) => {
                                status_message = Some(format!("Erreur : {err}"));
                            }
                        }
                        ctx.request_repaint();
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(80));
                    }
                }

                if keep_open {
                    let accent_border = permanent_override.then(|| DANGER_RED.gamma_multiply(0.75));
                    let is_running = executing.is_some();
                    egui::Window::new(format!("Confirmation — {}", dry_run.title))
                        .id(egui::Id::unique("cendre_cleanup_ready_modal"))
                        .order(egui::Order::Foreground)
                        .title_bar(false)
                        .collapsible(false)
                        .resizable(false)
                        .frame(modal_frame(accent_border))
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            ui.set_min_width(540.0);
                            ui.set_max_width(600.0);

                            // En-tête personnalisé de la modale
                            ui.horizontal(|ui| {
                                let badge_col = if permanent_override {
                                    DANGER_RED
                                } else {
                                    ACCENT_EMBER
                                };
                                let (icon_bg, _) =
                                    ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                                ui.painter().rect_filled(
                                    icon_bg,
                                    CornerRadius::same(8),
                                    if permanent_override {
                                        DANGER_RED.gamma_multiply(0.16)
                                    } else {
                                        BG_ELEVATED
                                    },
                                );
                                draw_icon(
                                    ui.painter(),
                                    icon_bg.shrink(6.0),
                                    if dry_run.requires_root {
                                        Icon::Shield
                                    } else {
                                        Icon::Trash
                                    },
                                    badge_col,
                                );
                                ui.add_space(4.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.label(
                                        RichText::new("Confirmer le nettoyage")
                                            .small()
                                            .color(TEXT_MUTED),
                                    );
                                    ui.label(
                                        RichText::new(&dry_run.title)
                                            .size(17.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_enabled_ui(!is_running, |ui| {
                                        let (r, resp) = ui
                                            .allocate_exact_size(Vec2::splat(24.0), Sense::click());
                                        draw_icon(
                                            ui.painter(),
                                            r.shrink(4.0),
                                            Icon::Close,
                                            TEXT_SECONDARY,
                                        );
                                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                                        {
                                            keep_open = false;
                                        }
                                    });
                                });
                            });

                            ui.add_space(10.0);
                            ui.separator();
                            ui.add_space(10.0);

                            ui.horizontal_wrapped(|ui| {
                                let safety_col = match dry_run.safety {
                                    SafetyLevel::Safe => OK_GREEN,
                                    SafetyLevel::Confirm => WARN_YELLOW,
                                    SafetyLevel::Info => TEXT_SECONDARY,
                                };
                                pill_badge(ui, dry_run.safety.label_fr(), safety_col);
                                pill_badge(
                                    ui,
                                    &format!(
                                        "Gain estimé : {}",
                                        format_bytes(dry_run.estimated_bytes)
                                    ),
                                    ACCENT_EMBER,
                                );
                                let rev_label = if dry_run.reversible && !permanent_override {
                                    "Réversible (corbeille)"
                                } else {
                                    "Irréversible"
                                };
                                pill_badge(
                                    ui,
                                    rev_label,
                                    if dry_run.reversible && !permanent_override {
                                        OK_GREEN
                                    } else {
                                        WARN_YELLOW
                                    },
                                );
                            });

                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("Commande exacte")
                                    .small()
                                    .strong()
                                    .color(TEXT_SECONDARY),
                            );
                            subtle_card_frame().show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let cmd_w = (ui.available_width() - 34.0).max(160.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(cmd_w, 0.0),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&dry_run.exact_command)
                                                    .monospace()
                                                    .color(TEXT_PRIMARY),
                                            );
                                        },
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                        copy_button(ui, &dry_run.exact_command);
                                    });
                                });
                            });

                            if !dry_run.details.trim().is_empty() {
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(&dry_run.details)
                                        .small()
                                        .color(TEXT_SECONDARY),
                                );
                            }

                            if let Some(warn) = &dry_run.active_process_warning {
                                ui.add_space(8.0);
                                Frame::new()
                                    .fill(DANGER_RED.gamma_multiply(0.14))
                                    .stroke(Stroke::new(1.0, DANGER_RED.gamma_multiply(0.5)))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            paint_icon(ui, Icon::Warning, 16.0, DANGER_RED);
                                            let ww = (ui.available_width() - 34.0).max(160.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(ww, 0.0),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.colored_label(DANGER_RED, warn);
                                                },
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    copy_button(ui, warn);
                                                },
                                            );
                                        });
                                    });
                            }

                            if request.action_id == "move_to_trash"
                                || request.action_id == "user_cache_trash"
                            {
                                ui.add_space(8.0);
                                ui.checkbox(
                                    &mut permanent_override,
                                    "Suppression définitive (contourne la corbeille XDG)",
                                );
                                request.permanent = permanent_override;
                            }

                            if let Some(msg) = &status_message {
                                ui.add_space(8.0);
                                let is_err = msg.starts_with("Erreur");
                                let msg_col = if is_err { DANGER_RED } else { WARN_YELLOW };
                                Frame::new()
                                    .fill(msg_col.gamma_multiply(0.12))
                                    .stroke(Stroke::new(1.0, msg_col.gamma_multiply(0.45)))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let tw = (ui.available_width() - 34.0).max(160.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(tw, 0.0),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.label(RichText::new(msg).small().color(msg_col));
                                                },
                                            );
                                            if is_err {
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        copy_button(ui, msg);
                                                    },
                                                );
                                            }
                                        });
                                    });
                            }

                            ui.add_space(14.0);
                            ui.separator();
                            ui.add_space(10.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let can_run =
                                    !is_running && dry_run.active_process_warning.is_none();
                                ui.add_enabled_ui(can_run, |ui| {
                                    let run_resp = if permanent_override {
                                        danger_button(ui, "Supprimer définitivement")
                                    } else {
                                        primary_button(ui, "Exécuter")
                                    };
                                    if run_resp.clicked() {
                                        let mut req_bg = request.clone();
                                        let requires_root = dry_run.requires_root;
                                        if requires_root {
                                            req_bg.path = None;
                                        }
                                        let pacman_bg = Arc::clone(&self.pacman_db);
                                        let (tx, rx) = mpsc::channel();
                                        std::thread::spawn(move || {
                                            let res = if requires_root {
                                                let exec_res = match HelperClient::connect(false) {
                                                    Ok(client) => client
                                                        .execute(&req_bg)
                                                        .map_err(|e| format!("{e:#}")),
                                                    Err(dbus_err) => {
                                                        execute_via_pkexec(&req_bg).map_err(|pk_err| {
                                                            format!(
                                                                "{dbus_err:#} | secours pkexec : {pk_err:#}"
                                                            )
                                                        })
                                                    }
                                                };
                                                if let Ok(ref ok_res) = exec_res {
                                                    let log = ActionLog::default_user();
                                                    let _ = log.append(&ActionLogEntry {
                                                        timestamp: chrono::Utc::now().to_rfc3339(),
                                                        action_id: ok_res.action_id.clone(),
                                                        command: ok_res.exact_command.clone(),
                                                        dry_run: false,
                                                        bytes_freed: ok_res.bytes_freed,
                                                        success: ok_res.success,
                                                        message: ok_res.message.clone(),
                                                    });
                                                }
                                                exec_res
                                            } else {
                                                let log = ActionLog::default_user();
                                                execute_action(&req_bg, &pacman_bg, &log)
                                                    .map_err(|e| format!("{e:#}"))
                                            };
                                            let _ = tx.send(res);
                                        });
                                        executing = Some(rx);
                                        status_message = Some("Exécution en cours...".into());
                                        ctx.request_repaint_after(Duration::from_millis(80));
                                    }
                                });
                                ui.add_enabled_ui(!is_running, |ui| {
                                    if secondary_button(ui, "Annuler").clicked() {
                                        keep_open = false;
                                    }
                                });
                                if is_running {
                                    ui.spinner();
                                }
                            });
                        });
                }

                if keep_open {
                    next_state = Some(CleanupModalState::Ready {
                        request,
                        dry_run,
                        permanent_override,
                        status_message,
                        executing,
                    });
                }
            }
        }

        self.cleanup_modal = next_state;
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.helper_probe_rx
            && let Ok(avail) = rx.try_recv()
        {
            self.helper_available = avail;
            self.helper_probe_rx = None;
        }

        let Some(handle) = &self.scan_handle else {
            return;
        };

        if let Ok(done) = handle.rx.try_recv() {
            self.findings = done.findings;
            self.pacman_db = done.pacman_db;
            match done.tree {
                Ok(t) => {
                    let root_p = t.root_path.clone();
                    self.tree = Some(t);
                    self.attribution = done.report;
                    self.tree_state.current_dir = NodeId::ROOT;
                    self.last_error = None;
                    self.refresh_growth_state(&root_p);
                }
                Err(e) => {
                    self.last_error = Some(e);
                }
            }
            self.scan_handle = None;
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn draw_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("cendre_sidebar")
            .default_size(226.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(ui, |ui| {
                // En-tête marque
                ui.horizontal(|ui| {
                    let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                    draw_flame_logo(ui.painter(), logo_rect);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("Cendre")
                                .size(18.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(18.0);
                ui.label(RichText::new("ANALYSE").small().strong().color(TEXT_MUTED));
                ui.add_space(4.0);

                let sources_badge =
                    (!self.findings.is_empty()).then(|| self.findings.len().to_string());
                let programs_badge = self
                    .attribution
                    .as_ref()
                    .map(|a| a.programs.len().to_string());
                let growth_badge = (self.growth_state.scans.len() >= 2)
                    .then(|| self.growth_state.scans.len().to_string());
                let live_badge = self.live_state.fanotify_enabled.then(|| "ON".to_string());

                if sidebar_nav_item(
                    ui,
                    Icon::Sources,
                    "Sources",
                    self.active_tab == ActiveTab::Sources,
                    sources_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Sources;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Programs,
                    "Programmes",
                    self.active_tab == ActiveTab::Programs,
                    programs_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Programs;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Tree,
                    "Arborescence",
                    self.active_tab == ActiveTab::Tree,
                    None,
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Tree;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Growth,
                    "Croissance",
                    self.active_tab == ActiveTab::Growth,
                    growth_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Growth;
                }
                if sidebar_nav_item(
                    ui,
                    Icon::Live,
                    "En direct",
                    self.active_tab == ActiveTab::Live,
                    live_badge.as_deref(),
                )
                .clicked()
                {
                    self.active_tab = ActiveTab::Live;
                }

                // Pied de barre latérale
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.label(
                        RichText::new("Doublons : czkawka-gui")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);

                    let log_label = format!("Journal ({})", self.recent_logs.len());
                    if sidebar_nav_item(ui, Icon::Log, &log_label, self.show_action_log, None)
                        .clicked()
                    {
                        self.show_action_log = !self.show_action_log;
                        if self.show_action_log {
                            self.recent_logs = ActionLog::default_user().read_recent(30);
                        }
                    }

                    ui.add_space(6.0);
                    let helper_card = subtle_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            paint_icon(
                                ui,
                                Icon::Shield,
                                15.0,
                                if self.helper_available {
                                    OK_GREEN
                                } else {
                                    TEXT_MUTED
                                },
                            );
                            ui.label(RichText::new("Helper D-Bus").small().color(TEXT_SECONDARY));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(if self.helper_available {
                                        "Actif"
                                    } else {
                                        "Inactif"
                                    })
                                    .small()
                                    .strong()
                                    .color(
                                        if self.helper_available {
                                            OK_GREEN
                                        } else {
                                            TEXT_MUTED
                                        },
                                    ),
                                );
                                status_dot(
                                    ui,
                                    if self.helper_available {
                                        OK_GREEN
                                    } else {
                                        TEXT_MUTED
                                    },
                                    7.0,
                                );
                            });
                        });
                    });
                    if helper_card
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Cliquer pour revérifier le statut de cendre-helper")
                        .clicked()
                    {
                        self.probe_helper();
                    }
                });
            });
    }

    fn draw_action_log_drawer(&mut self, ui: &mut egui::Ui) {
        if !self.show_action_log {
            return;
        }
        egui::Panel::right("action_log_panel")
            .default_size(360.0)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::same(14)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    paint_icon(ui, Icon::Log, 17.0, ACCENT_EMBER);
                    ui.label(
                        RichText::new("Journal des actions")
                            .size(16.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                        draw_icon(ui.painter(), r.shrink(3.0), Icon::Close, TEXT_SECONDARY);
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.show_action_log = false;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    if self.recent_logs.is_empty() {
                        ui.label(RichText::new("Aucune action enregistrée.").color(TEXT_MUTED));
                    }
                    for entry in &self.recent_logs {
                        card_frame().inner_margin(Margin::same(10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&entry.action_id).strong().color(TEXT_PRIMARY),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    pill_badge(
                                        ui,
                                        if entry.success { "OK" } else { "Erreur" },
                                        if entry.success { OK_GREEN } else { DANGER_RED },
                                    );
                                });
                            });
                            ui.label(RichText::new(&entry.timestamp).small().color(TEXT_MUTED));
                            ui.add_space(4.0);
                            subtle_card_frame()
                                .inner_margin(Margin::same(7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let cw = (ui.available_width() - 32.0).max(120.0);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(cw, 0.0),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&entry.command)
                                                        .small()
                                                        .monospace()
                                                        .color(TEXT_SECONDARY),
                                                );
                                            },
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                            copy_button(ui, &entry.command);
                                        });
                                    });
                                });
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "{} — {}",
                                    format_bytes(entry.bytes_freed),
                                    entry.message
                                ))
                                .small()
                                .color(if entry.success {
                                    OK_GREEN
                                } else {
                                    DANGER_RED
                                }),
                            );
                        });
                        ui.add_space(6.0);
                    }
                });
            });
    }

    fn draw_top_header(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("cendre_header")
            .frame(
                Frame::new()
                    .fill(BG_CANVAS)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(18, 12)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Cible").small().strong().color(TEXT_MUTED));
                    let path_resp = subtle_card_frame()
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.root_input)
                                    .frame(Frame::NONE)
                                    .desired_width(270.0),
                            )
                        })
                        .inner;
                    if path_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && self.scan_handle.is_none()
                    {
                        self.start_scan();
                    }

                    if secondary_button(ui, "/").clicked() {
                        self.root_input = "/".to_string();
                        if self.scan_handle.is_none() {
                            self.start_scan();
                        }
                    }
                    if secondary_button(ui, "~").clicked()
                        && let Some(home) = std::env::var_os("HOME")
                    {
                        self.root_input = home.to_string_lossy().into_owned();
                        if self.scan_handle.is_none() {
                            self.start_scan();
                        }
                    }

                    if let Some(handle) = &self.scan_handle {
                        if danger_icon_button(ui, Icon::Stop, "Annuler").clicked() {
                            handle.progress.cancel();
                        }
                        ui.spinner();
                        let files = handle.progress.files_scanned.load(Ordering::Relaxed);
                        let bytes = handle.progress.allocated_bytes.load(Ordering::Relaxed);
                        pill_badge(
                            ui,
                            &format!("{files} fichiers | {}", format_bytes(bytes)),
                            ACCENT_EMBER,
                        );
                    } else if primary_icon_button(ui, Icon::Scan, "Scanner").clicked() {
                        self.start_scan();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(tree) = &self.tree {
                            let root_alloc = tree
                                .get(NodeId::ROOT)
                                .map(|n| n.allocated_bytes)
                                .unwrap_or(0);
                            pill_badge(
                                ui,
                                &format!(
                                    "{} | {} ms",
                                    format_bytes(root_alloc),
                                    tree.scan_duration_ms
                                ),
                                TEXT_SECONDARY,
                            );
                        }
                    });
                });
            });
    }
}

impl eframe::App for CendreApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_scan(&ctx);
        if self.active_tab == ActiveTab::Live {
            ctx.request_repaint_after(Duration::from_millis(1500));
        }
        self.draw_cleanup_modal(&ctx);

        // Ordre important : gauche et droite avant haut pour une barre latérale pleine hauteur
        self.draw_sidebar(ui);
        self.draw_action_log_drawer(ui);
        self.draw_top_header(ui);

        egui::CentralPanel::default()
            .frame(
                Frame::central_panel(ui.style())
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::same(18)),
            )
            .show(ui, |ui| {
                if let Some(err) = self.last_error.clone() {
                    Frame::new()
                        .fill(DANGER_RED.gamma_multiply(0.14))
                        .stroke(Stroke::new(1.0, DANGER_RED.gamma_multiply(0.5)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                paint_icon(ui, Icon::Warning, 16.0, DANGER_RED);
                                ui.colored_label(DANGER_RED, format!("Erreur : {err}"));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (r, resp) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                    draw_icon(ui.painter(), r, Icon::Close, DANGER_RED);
                                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        self.last_error = None;
                                    }
                                    copy_button(ui, &err);
                                });
                            });
                        });
                    ui.add_space(10.0);
                }

                if let Some((msg, freed)) = self.last_cleanup_notice.clone() {
                    Frame::new()
                        .fill(OK_GREEN.gamma_multiply(0.12))
                        .stroke(Stroke::new(1.0, OK_GREEN.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                status_dot(ui, OK_GREEN, 8.0);
                                ui.colored_label(
                                    OK_GREEN,
                                    format!("Nettoyage terminé ({}) : {msg}", format_bytes(freed)),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (r, resp) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                    draw_icon(ui.painter(), r, Icon::Close, OK_GREEN);
                                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        self.last_cleanup_notice = None;
                                    }
                                    if self.scan_handle.is_none()
                                        && secondary_button(ui, "Rescanner").clicked()
                                    {
                                        self.last_cleanup_notice = None;
                                        self.start_scan();
                                    }
                                });
                            });
                        });
                    ui.add_space(10.0);
                }

                match self.active_tab {
                    ActiveTab::Sources => {
                        if let Some(req) =
                            draw_sources_view(ui, &self.findings, &mut self.sources_state)
                        {
                            self.open_cleanup_modal(req);
                        }
                    }
                    ActiveTab::Programs => {
                        draw_programs_view(ui, self.attribution.as_ref(), &mut self.programs_state);
                    }
                    ActiveTab::Tree => {
                        let empty_owners: Vec<String> = Vec::new();
                        let owners = self
                            .attribution
                            .as_ref()
                            .map(|a| a.owner_names.as_slice())
                            .unwrap_or(&empty_owners);
                        let trash_paths =
                            draw_tree_view(ui, self.tree.as_ref(), owners, &mut self.tree_state);
                        if let Some(first_path) = trash_paths.into_iter().next() {
                            self.open_cleanup_modal(CleanupRequest {
                                action_id: "move_to_trash".into(),
                                path: Some(first_path),
                                keep_count: None,
                                permanent: false,
                            });
                        }
                    }
                    ActiveTab::Growth => {
                        if let Some((old_id, new_id)) = draw_growth_view(ui, &mut self.growth_state)
                            && let Ok(history) =
                                HistoryStore::open(&self.index_paths.history_db_path)
                            && let Ok(sum) = history.growth_between(old_id, new_id)
                        {
                            self.growth_state.summary = Some(sum);
                        }
                    }
                    ActiveTab::Live => draw_live_view(ui, &mut self.live_state),
                }
            });
    }
}
