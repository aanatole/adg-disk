//! Détecteurs de sources Arch Linux, base pacman et attribution par programme en 5 couches.

pub mod attribution;
pub mod detectors;
pub mod markers;
pub mod pacman;
pub mod xdg;

pub use attribution::{AttributionReport, OwnerLayer, ProgramUsage, attribute_tree};
pub use detectors::{
    CommandOutput, CommandRunner, DetectorContext, SourceCategory, SourceDetailItem,
    SourceDetector, SourceFinding, SystemCommandRunner, run_all_detectors,
};
pub use markers::{ProjectMarker, detect_project_marker};
pub use pacman::{PackageInfo, PacmanDb};
pub use xdg::{AliasTable, DesktopEntry, XdgResolution, XdgResolver};
