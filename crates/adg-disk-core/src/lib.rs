//! Cœur d'adg-disk : scanner parallèle POSIX/APFS, arbre compact en arène,
//! détection des montages et firmlinks macOS, fichiers supprimés encore ouverts (`lsof +L1`),
//! diff et export ncdu.

pub mod diff;
pub mod format;
pub mod mounts;
pub mod ncdu;
pub mod open_deleted;
pub mod scanner;
pub mod tree;

pub use diff::{DiffEntry, ScanDiff, diff_maps, diff_trees};
pub use format::{
    format_bar, format_bytes, format_optional_bytes, format_rate, format_signed_bytes, parse_size,
};
pub use mounts::{MountEntry, MountTable, parse_mount_output};
pub use ncdu::{export_ncdu_json, import_ncdu_json};
pub use open_deleted::{
    OpenDeletedFile, OpenDeletedReport, parse_lsof_open_deleted, scan_open_deleted,
};
pub use scanner::{ScanOptions, ScanProgress, ScannerBackend, scan};
pub use tree::{Confidence, DirSummary, FileKind, Node, NodeId, ScanError, ScanTree};
