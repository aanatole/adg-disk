//! État principal et boucle d'interface `CendreApp`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use cendre_core::{NodeId, ScanOptions, ScanProgress, ScanTree, format_bytes, scan};
use cendre_helper::HelperClient;
use cendre_index::{
    HistoryStore, IndexPaths, load_attribution_cache, load_observed_creators_for_uid,
    load_pacman_db_smart, load_snapshot, save_attribution_cache, save_snapshot,
};
use cendre_sources::{
    ActionLog, ActionLogEntry, AttributionReport, CleanupRequest, DetectorContext, DryRunResult,
    ExecutionResult, PacmanDb, SourceFinding, SystemCommandRunner, XdgResolver, attribute_tree,
    execute_action, run_all_detectors, simulate_action,
};
use egui::RichText;

use crate::theme::{
    ACCENT_EMBER, BG_DARK, BG_PANEL, DANGER_RED, OK_GREEN, TEXT_MUTED, WARN_YELLOW,
    apply_cendre_theme,
};
use crate::views::growth::{GrowthViewState, draw_growth_view};
use crate::views::live::{LiveViewState, draw_live_view};
use crate::views::programs::{ProgramsViewState, draw_programs_view};
use crate::views::sources::{SourcesViewState, draw_sources_view};
use crate::views::tree::{TreeViewState, draw_tree_view};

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

    fn open_cleanup_modal(&mut self, req: CleanupRequest) {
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
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        self.cleanup_modal = Some(CleanupModalState::Simulating { title, rx });
    }

    fn draw_cleanup_modal(&mut self, ctx: &egui::Context) {
        let Some(state) = self.cleanup_modal.take() else {
            return;
        };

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
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Simulation de l'action en cours...");
                            });
                            if ui.button("Annuler").clicked() {
                                keep = false;
                            }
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
                                self.tree_state.trash_feedback = Some(exec_res.message);
                                keep_open = false;
                                self.start_scan();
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
                    egui::Window::new(format!("Confirmation — {}", dry_run.title))
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            ui.set_min_width(480.0);
                            ui.label(format!(
                                "Niveau : {} | Gain estimé : {} | Réversible : {}",
                                dry_run.safety.label_fr(),
                                format_bytes(dry_run.estimated_bytes),
                                if dry_run.reversible && !permanent_override {
                                    "Oui (corbeille)"
                                } else {
                                    "Non"
                                }
                            ));
                            ui.add_space(6.0);
                            ui.label(RichText::new("Commande exacte :").strong());
                            ui.code(&dry_run.exact_command);

                            if !dry_run.details.trim().is_empty() {
                                ui.add_space(4.0);
                                ui.label(RichText::new(&dry_run.details).small().color(TEXT_MUTED));
                            }

                            if let Some(warn) = &dry_run.active_process_warning {
                                ui.add_space(6.0);
                                ui.colored_label(DANGER_RED, warn);
                            }

                            if request.action_id == "move_to_trash"
                                || request.action_id == "user_cache_trash"
                            {
                                ui.checkbox(
                                    &mut permanent_override,
                                    "Suppression définitive (contourne la corbeille XDG)",
                                );
                                request.permanent = permanent_override;
                            }

                            if let Some(msg) = &status_message {
                                ui.add_space(6.0);
                                ui.label(RichText::new(msg).color(WARN_YELLOW));
                            }

                            ui.add_space(10.0);
                            let is_running = executing.is_some();
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(!is_running, egui::Button::new("Annuler"))
                                    .clicked()
                                {
                                    keep_open = false;
                                }
                                let can_run =
                                    !is_running && dry_run.active_process_warning.is_none();
                                if ui
                                    .add_enabled(can_run, egui::Button::new("Exécuter"))
                                    .clicked()
                                {
                                    let req_bg = request.clone();
                                    let requires_root = dry_run.requires_root;
                                    let pacman_bg = Arc::clone(&self.pacman_db);
                                    let (tx, rx) = mpsc::channel();
                                    std::thread::spawn(move || {
                                        let res = if requires_root {
                                            HelperClient::connect(false)
                                                .and_then(|c| c.execute(&req_bg))
                                                .map_err(|e| e.to_string())
                                        } else {
                                            let log = ActionLog::default_user();
                                            execute_action(&req_bg, &pacman_bg, &log)
                                                .map_err(|e| e.to_string())
                                        };
                                        let _ = tx.send(res);
                                    });
                                    executing = Some(rx);
                                    status_message = Some("Exécution en cours...".into());
                                    ctx.request_repaint_after(Duration::from_millis(80));
                                }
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
}

impl eframe::App for CendreApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_scan(&ctx);
        if self.active_tab == ActiveTab::Live {
            ctx.request_repaint_after(Duration::from_millis(1500));
        }
        self.draw_cleanup_modal(&ctx);

        egui::Panel::top("cendre_topbar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("🔥 CENDRE")
                        .strong()
                        .size(18.0)
                        .color(ACCENT_EMBER),
                );
                ui.separator();
                ui.label("Racine :");
                ui.add(egui::TextEdit::singleline(&mut self.root_input).desired_width(240.0));
                if ui.button("/").clicked() {
                    self.root_input = "/".to_string();
                }
                if ui.button("~").clicked()
                    && let Some(home) = std::env::var_os("HOME")
                {
                    self.root_input = home.to_string_lossy().into_owned();
                }

                if let Some(handle) = &self.scan_handle {
                    if ui.button("Annuler").clicked() {
                        handle.progress.cancel();
                    }
                    let files = handle.progress.files_scanned.load(Ordering::Relaxed);
                    let bytes = handle.progress.allocated_bytes.load(Ordering::Relaxed);
                    ui.spinner();
                    ui.label(format!("{files} fichiers • {}", format_bytes(bytes)));
                } else if ui.button("Scanner").clicked() {
                    self.start_scan();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Journal").clicked() {
                        self.show_action_log = !self.show_action_log;
                        if self.show_action_log {
                            self.recent_logs = ActionLog::default_user().read_recent(30);
                        }
                    }
                    ui.colored_label(
                        if self.helper_available {
                            OK_GREEN
                        } else {
                            TEXT_MUTED
                        },
                        if self.helper_available {
                            "Helper D-Bus : actif"
                        } else {
                            "Helper D-Bus : inactif"
                        },
                    );
                    ui.label(
                        RichText::new("Doublons : czkawka-gui")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    if let Some(tree) = &self.tree {
                        let root_alloc = tree
                            .get(NodeId::ROOT)
                            .map(|n| n.allocated_bytes)
                            .unwrap_or(0);
                        ui.label(
                            RichText::new(format!(
                                "{} en {} ms",
                                format_bytes(root_alloc),
                                tree.scan_duration_ms
                            ))
                            .small()
                            .color(TEXT_MUTED),
                        );
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (ActiveTab::Sources, "Sources"),
                    (ActiveTab::Programs, "Programmes"),
                    (ActiveTab::Tree, "Arborescence"),
                    (ActiveTab::Growth, "Croissance"),
                    (ActiveTab::Live, "En direct"),
                ] {
                    if ui.selectable_label(self.active_tab == tab, label).clicked() {
                        self.active_tab = tab;
                    }
                }
            });
            ui.add_space(4.0);
        });

        if self.show_action_log {
            egui::Panel::right("action_log_panel")
                .default_size(340.0)
                .show(ui, |ui| {
                    ui.heading("Journal des actions");
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if self.recent_logs.is_empty() {
                            ui.label(RichText::new("Aucune action enregistrée.").color(TEXT_MUTED));
                        }
                        for entry in &self.recent_logs {
                            egui::Frame::group(ui.style()).fill(BG_DARK).show(ui, |ui| {
                                ui.label(RichText::new(&entry.action_id).strong());
                                ui.label(RichText::new(&entry.timestamp).small().color(TEXT_MUTED));
                                ui.code(&entry.command);
                                ui.colored_label(
                                    if entry.success { OK_GREEN } else { DANGER_RED },
                                    format!(
                                        "{} — {}",
                                        format_bytes(entry.bytes_freed),
                                        entry.message
                                    ),
                                );
                            });
                        }
                    });
                });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).fill(BG_PANEL))
            .show(ui, |ui| {
                if let Some(err) = &self.last_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("Erreur : {err}"));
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
