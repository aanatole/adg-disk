//! Registre d'applications/Homebrew macOS, détecteurs de sources, attribution en 4 couches, I/O libproc et nettoyage sûr.

pub mod apps;
pub mod attribution;
pub mod cleanup;
pub mod command;
pub mod detectors;
pub mod library;
pub mod live_io;
pub mod markers;

pub use apps::{AppRegistry, InstalledPackage, PackageKind};
pub use attribution::{AttributionReport, OwnerLayer, ProgramUsage, attribute_tree};
pub use cleanup::{
    ActionLog, ActionLogEntry, CleanupActionId, CleanupActionSpec, CleanupRequest, DryRunResult,
    ElevationMode, ExecutionResult, SafetyLevel, execute_action, execute_elevated,
    is_process_running, is_protected_path, list_catalog, move_to_trash, simulate_action,
};
pub use command::{CommandError, CommandOutput, CommandRunner, SystemCommandRunner};
pub use detectors::{
    DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding,
    run_all_detectors,
};
pub use library::{AliasTable, LibraryResolution, LibraryResolver, default_alias_path};
pub use live_io::{AppIoRate, LiveIoMonitor, LiveIoSnapshot, ProcIoRate, normalize_app_name};
pub use markers::{ProjectMarker, detect_project_marker};
