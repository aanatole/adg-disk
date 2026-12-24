//! Disques, volumes et santé SMART, lus et pilotés par le service D-Bus UDisks2.
//!
//! Aucun privilège n'est ajouté à hdg-disk : UDisks2 fait le travail et Polkit décide, comme pour
//! un gestionnaire de fichiers.

mod busy;
mod client;
mod model;
mod props;

pub use client::{Client, watch};
pub use model::{
    Drive, DriveKind, Health, HealthStatus, StorageState, Usage, Volume, VolumeContent,
};
