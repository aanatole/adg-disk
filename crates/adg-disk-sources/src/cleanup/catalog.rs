//! Catalogue fermé des actions de nettoyage macOS.

use serde::{Deserialize, Serialize};

/// Niveau de prudence d'une action de nettoyage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SafetyLevel {
    Safe,
    Confirm,
    Info,
}

impl SafetyLevel {
    pub fn label_fr(self) -> &'static str {
        match self {
            Self::Safe => "Sûr",
            Self::Confirm => "À confirmer",
            Self::Info => "Information",
        }
    }
}

/// Identifiants fermés (liste blanche) des actions de nettoyage autorisées sur macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupActionId {
    XcodeDerivedDataClean,
    XcodeSimulatorsPrune,
    BrewCleanup,
    BrewAutoremove,
    TimeMachineThin,
    CrashReportsClean,
    UserLogsClean,
    CargoCleanProject,
    CargoGc,
    UserCacheTrash,
    DockerPrune,
    PodmanPrune,
    Qcow2Compact,
    TrashEmpty,
    MoveToTrash,
    RestartProcessInfo,
}

impl CleanupActionId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::XcodeDerivedDataClean => "xcode_derived_data_clean",
            Self::XcodeSimulatorsPrune => "xcode_simulators_prune",
            Self::BrewCleanup => "brew_cleanup",
            Self::BrewAutoremove => "brew_autoremove",
            Self::TimeMachineThin => "tm_thin_snapshots",
            Self::CrashReportsClean => "crash_reports_clean",
            Self::UserLogsClean => "user_logs_clean",
            Self::CargoCleanProject => "cargo_clean_project",
            Self::CargoGc => "cargo_gc",
            Self::UserCacheTrash => "user_cache_trash",
            Self::DockerPrune => "docker_prune",
            Self::PodmanPrune => "podman_prune",
            Self::Qcow2Compact => "qcow2_compact",
            Self::TrashEmpty => "trash_empty",
            Self::MoveToTrash => "move_to_trash",
            Self::RestartProcessInfo => "restart_process_info",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "xcode_derived_data_clean" => Some(Self::XcodeDerivedDataClean),
            "xcode_simulators_prune" => Some(Self::XcodeSimulatorsPrune),
            "brew_cleanup" => Some(Self::BrewCleanup),
            "brew_autoremove" => Some(Self::BrewAutoremove),
            "tm_thin_snapshots" => Some(Self::TimeMachineThin),
            "crash_reports_clean" => Some(Self::CrashReportsClean),
            "user_logs_clean" => Some(Self::UserLogsClean),
            "cargo_clean_project" => Some(Self::CargoCleanProject),
            "cargo_gc" => Some(Self::CargoGc),
            "user_cache_trash" => Some(Self::UserCacheTrash),
            "docker_prune" => Some(Self::DockerPrune),
            "podman_prune" => Some(Self::PodmanPrune),
            "qcow2_compact" => Some(Self::Qcow2Compact),
            "trash_empty" => Some(Self::TrashEmpty),
            "move_to_trash" => Some(Self::MoveToTrash),
            "restart_process_info" => Some(Self::RestartProcessInfo),
            _ => None,
        }
    }

    /// Actions qui opèrent sur un chemin fourni par l'appelant.
    pub fn takes_path(self) -> bool {
        matches!(
            self,
            Self::CargoCleanProject | Self::UserCacheTrash | Self::MoveToTrash | Self::Qcow2Compact
        )
    }

    /// Actions système sans chemin libre autorisées à demander une élévation administrateur.
    pub fn allowed_with_elevation(self) -> bool {
        matches!(self, Self::TimeMachineThin)
    }
}

/// Description statique d'une entrée du catalogue de nettoyage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupActionSpec {
    pub id: CleanupActionId,
    pub id_str: String,
    pub title: String,
    pub description: String,
    pub safety: SafetyLevel,
    pub reversible: bool,
    pub requires_root: bool,
}

/// Catalogue complet des actions de nettoyage sûres sur macOS.
pub fn list_catalog() -> Vec<CleanupActionSpec> {
    vec![
        CleanupActionSpec {
            id: CleanupActionId::XcodeDerivedDataClean,
            id_str: "xcode_derived_data_clean".into(),
            title: "Supprimer Xcode DerivedData".into(),
            description: "Vide ~/Library/Developer/Xcode/DerivedData (recompilé à la demande)"
                .into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::XcodeSimulatorsPrune,
            id_str: "xcode_simulators_prune".into(),
            title: "Supprimer les simulateurs indisponibles".into(),
            description: "Exécute xcrun simctl delete unavailable".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::BrewCleanup,
            id_str: "brew_cleanup".into(),
            title: "Nettoyer le cache Homebrew".into(),
            description: "Exécute brew cleanup --prune=all".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::BrewAutoremove,
            id_str: "brew_autoremove".into(),
            title: "Retirer les dépendances Homebrew inutilisées".into(),
            description: "Exécute brew autoremove".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::TimeMachineThin,
            id_str: "tm_thin_snapshots".into(),
            title: "Purger les snapshots locaux Time Machine".into(),
            description: "Exécute tmutil thinlocalsnapshots / 10000000000 4".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: true,
        },
        CleanupActionSpec {
            id: CleanupActionId::CrashReportsClean,
            id_str: "crash_reports_clean".into(),
            title: "Supprimer les rapports de plantage > 7 jours".into(),
            description: "Purge les fichiers anciens de ~/Library/Logs/DiagnosticReports".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::UserLogsClean,
            id_str: "user_logs_clean".into(),
            title: "Purger les journaux utilisateur > 30 jours".into(),
            description: "Supprime les vieux journaux sous ~/Library/Logs".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::CargoCleanProject,
            id_str: "cargo_clean_project".into(),
            title: "Nettoyer les artefacts d'un projet Cargo".into(),
            description: "Exécute cargo clean --manifest-path <projet>/Cargo.toml".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::CargoGc,
            id_str: "cargo_gc".into(),
            title: "Nettoyer le cache global Cargo".into(),
            description: "Exécute cargo-cache cache -a si installé".into(),
            safety: SafetyLevel::Safe,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::UserCacheTrash,
            id_str: "user_cache_trash".into(),
            title: "Déplacer un cache ou dossier vers la Corbeille".into(),
            description: "Réversible via ~/.Trash (ou suppression définitive avec --permanent)"
                .into(),
            safety: SafetyLevel::Safe,
            reversible: true,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::DockerPrune,
            id_str: "docker_prune".into(),
            title: "Nettoyer Docker / OrbStack / Colima".into(),
            description: "Exécute docker system prune -f && docker builder prune -f".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::PodmanPrune,
            id_str: "podman_prune".into(),
            title: "Nettoyer Podman".into(),
            description: "Exécute podman system prune -f".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::Qcow2Compact,
            id_str: "qcow2_compact".into(),
            title: "Compacter une image disque de VM".into(),
            description: "Exécute qemu-img convert pour réduire une image qcow2".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::TrashEmpty,
            id_str: "trash_empty".into(),
            title: "Vider la Corbeille personnelle".into(),
            description: "Supprime définitivement le contenu de ~/.Trash".into(),
            safety: SafetyLevel::Confirm,
            reversible: false,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::MoveToTrash,
            id_str: "move_to_trash".into(),
            title: "Mettre un élément à la Corbeille".into(),
            description: "Déplace le chemin choisi vers la Corbeille macOS (~/.Trash ou .Trashes)"
                .into(),
            safety: SafetyLevel::Safe,
            reversible: true,
            requires_root: false,
        },
        CleanupActionSpec {
            id: CleanupActionId::RestartProcessInfo,
            id_str: "restart_process_info".into(),
            title: "Fichiers supprimés encore ouverts".into(),
            description: "Action informative : redémarrez l'application indiquée par lsof +L1"
                .into(),
            safety: SafetyLevel::Info,
            reversible: true,
            requires_root: false,
        },
    ]
}
