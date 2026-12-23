//! Helper D-Bus privilégié de Cendre (`org.cendre.Helper`), autorisé par Polkit.

pub mod client;
pub mod dbus_service;
pub mod fanotify;
pub mod polkit;

pub use client::{HelperClient, HelperProxy, execute_via_pkexec, load_observed_creators};
pub use dbus_service::{
    BUS_NAME, CendreHelperService, FanotifyEventDto, FanotifyEventLog, OBJECT_PATH,
};
pub use fanotify::FanotifyWatcher;
