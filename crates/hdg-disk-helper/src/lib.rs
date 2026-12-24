//! Helper D-Bus privilégié de hdg-disk (`io.github.hdg_zero.Disk`), autorisé par Polkit.

pub mod client;
pub mod dbus_service;
pub mod fanotify;
pub mod polkit;

pub use client::{HelperClient, HelperProxy, execute_via_pkexec, load_observed_creators};
pub use dbus_service::{
    BUS_NAME, DiskHelperService, FanotifyEventDto, FanotifyEventLog, OBJECT_PATH,
};
pub use fanotify::FanotifyWatcher;
