//! Mesure d'I/O disque en direct sur macOS via `libproc` (`proc_listallpids`, `proc_name`, `proc_pid_rusage`).

use std::collections::HashMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};

/// Débit et cumul d'I/O agrégés par application (regroupe les processus Helper).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppIoRate {
    pub name: String,
    pub process_count: usize,
    pub read_bytes_total: u64,
    pub write_bytes_total: u64,
    pub read_bytes_per_sec: u64,
    pub write_bytes_per_sec: u64,
}

/// Débit et cumul d'I/O d'un processus individuel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcIoRate {
    pub pid: u32,
    pub comm: String,
    pub read_bytes_total: u64,
    pub write_bytes_total: u64,
    pub read_bytes_per_sec: u64,
    pub write_bytes_per_sec: u64,
}

/// Instantané complet des écritures/lectures en direct.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveIoSnapshot {
    pub apps: Vec<AppIoRate>,
    pub procs: Vec<ProcIoRate>,
    pub unreadable_procs: usize,
}

/// Échantillonneur différentiel d'I/O en direct.
#[derive(Debug)]
pub struct LiveIoMonitor {
    last_sample: Option<Instant>,
    prev_procs: HashMap<u32, (u64, u64)>,
}

impl Default for LiveIoMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveIoMonitor {
    pub fn new() -> Self {
        Self {
            last_sample: None,
            prev_procs: HashMap::new(),
        }
    }

    /// Prend un relevé I/O en direct (`libproc` sur macOS, vide sur les autres OS).
    pub fn sample(&mut self) -> LiveIoSnapshot {
        #[cfg(target_os = "macos")]
        {
            let (records, unreadable) = collect_macos_proc_io();
            self.sample_from_records(&records, unreadable)
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.sample_from_records(&[], 0)
        }
    }

    /// Calcule les débits différentiels à partir de tuples `(pid, comm, read_bytes, write_bytes)`.
    pub fn sample_from_records(
        &mut self,
        records: &[(u32, String, u64, u64)],
        unreadable_procs: usize,
    ) -> LiveIoSnapshot {
        let now = Instant::now();
        let dt_secs = self
            .last_sample
            .map(|prev| now.duration_since(prev).as_secs_f64().max(0.05))
            .unwrap_or(0.0);

        let mut cur_procs: HashMap<u32, (u64, u64)> = HashMap::new();
        let mut procs = Vec::new();
        let mut app_totals: HashMap<String, (usize, u64, u64, u64, u64)> = HashMap::new();

        for (pid, comm, r_tot, w_tot) in records {
            cur_procs.insert(*pid, (*r_tot, *w_tot));
            let (r_rate, w_rate) = if dt_secs > 0.0
                && let Some(&(prev_r, prev_w)) = self.prev_procs.get(pid)
            {
                (
                    ((r_tot.saturating_sub(prev_r)) as f64 / dt_secs) as u64,
                    ((w_tot.saturating_sub(prev_w)) as f64 / dt_secs) as u64,
                )
            } else {
                (0, 0)
            };

            if *r_tot > 0 || *w_tot > 0 {
                let app_name = normalize_app_name(comm);
                let slot = app_totals.entry(app_name).or_insert((0, 0, 0, 0, 0));
                slot.0 += 1;
                slot.1 = slot.1.saturating_add(*r_tot);
                slot.2 = slot.2.saturating_add(*w_tot);
                slot.3 = slot.3.saturating_add(r_rate);
                slot.4 = slot.4.saturating_add(w_rate);

                procs.push(ProcIoRate {
                    pid: *pid,
                    comm: comm.clone(),
                    read_bytes_total: *r_tot,
                    write_bytes_total: *w_tot,
                    read_bytes_per_sec: r_rate,
                    write_bytes_per_sec: w_rate,
                });
            }
        }

        let mut apps: Vec<AppIoRate> = app_totals
            .into_iter()
            .map(
                |(
                    name,
                    (
                        process_count,
                        read_bytes_total,
                        write_bytes_total,
                        read_bytes_per_sec,
                        write_bytes_per_sec,
                    ),
                )| {
                    AppIoRate {
                        name,
                        process_count,
                        read_bytes_total,
                        write_bytes_total,
                        read_bytes_per_sec,
                        write_bytes_per_sec,
                    }
                },
            )
            .collect();

        apps.sort_unstable_by_key(|a| {
            std::cmp::Reverse((a.write_bytes_per_sec, a.write_bytes_total))
        });
        procs.sort_unstable_by_key(|p| {
            std::cmp::Reverse((p.write_bytes_per_sec, p.write_bytes_total))
        });

        self.prev_procs = cur_procs;
        self.last_sample = Some(now);

        LiveIoSnapshot {
            apps,
            procs,
            unreadable_procs,
        }
    }
}

/// Regroupe les processus helpers macOS sous le nom de leur application parente.
pub fn normalize_app_name(comm: &str) -> String {
    let trimmed = comm.trim();
    if let Some((base, _)) = trimmed.split_once(" Helper") {
        return base.trim().to_string();
    }
    if let Some(base) = trimmed.strip_suffix(" Web Content") {
        return base.trim().to_string();
    }
    trimmed.to_string()
}

#[cfg(target_os = "macos")]
fn collect_macos_proc_io() -> (Vec<(u32, String, u64, u64)>, usize) {
    use std::ffi::CStr;
    use std::mem::MaybeUninit;

    const RUSAGE_INFO_V2: libc::c_int = 2;

    #[repr(C)]
    struct RusageInfoV2 {
        ri_uuid: [u8; 16],
        ri_user_time: u64,
        ri_system_time: u64,
        ri_pkg_idle_wkups: u64,
        ri_interrupt_wkups: u64,
        ri_pageins: u64,
        ri_wired_size: u64,
        ri_resident_size: u64,
        ri_phys_footprint: u64,
        ri_proc_start_abstime: u64,
        ri_proc_exit_abstime: u64,
        ri_child_user_time: u64,
        ri_child_system_time: u64,
        ri_child_pkg_idle_wkups: u64,
        ri_child_interrupt_wkups: u64,
        ri_child_pageins: u64,
        ri_child_elapsed_abstime: u64,
        ri_diskio_bytesread: u64,
        ri_diskio_byteswritten: u64,
    }

    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut libc::c_void, buffersize: libc::c_int) -> libc::c_int;
        fn proc_name(pid: libc::c_int, buffer: *mut libc::c_void, buffersize: u32) -> libc::c_int;
        fn proc_pid_rusage(
            pid: libc::c_int,
            flavor: libc::c_int,
            buffer: *mut *mut libc::c_void,
        ) -> libc::c_int;
    }

    let mut records = Vec::new();
    let mut unreadable = 0usize;

    unsafe {
        let count = proc_listallpids(std::ptr::null_mut(), 0);
        if count <= 0 {
            return (records, unreadable);
        }
        let capacity = (count as usize) + 64;
        let mut pids: Vec<libc::pid_t> = vec![0; capacity];
        let filled = proc_listallpids(
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int,
        );
        if filled <= 0 {
            return (records, unreadable);
        }

        let mut name_buf = [0u8; 256];
        for &pid in pids.iter().take(filled as usize) {
            if pid <= 0 {
                continue;
            }
            let mut info = MaybeUninit::<RusageInfoV2>::uninit();
            let rc = proc_pid_rusage(
                pid,
                RUSAGE_INFO_V2,
                (&mut info as *mut MaybeUninit<RusageInfoV2>).cast(),
            );
            if rc != 0 {
                unreadable += 1;
                continue;
            }
            let info = info.assume_init();
            let name_len = proc_name(pid, name_buf.as_mut_ptr().cast(), name_buf.len() as u32);
            let comm = if name_len > 0 {
                CStr::from_ptr(name_buf.as_ptr().cast())
                    .to_string_lossy()
                    .into_owned()
            } else {
                format!("pid:{pid}")
            };
            records.push((
                pid as u32,
                comm,
                info.ri_diskio_bytesread,
                info.ri_diskio_byteswritten,
            ));
        }
    }

    (records, unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_macos_helpers_and_computes_differential_rates() {
        assert_eq!(
            normalize_app_name("Google Chrome Helper (Renderer)"),
            "Google Chrome"
        );
        assert_eq!(normalize_app_name("Safari Web Content"), "Safari");
        assert_eq!(normalize_app_name("Xcode"), "Xcode");

        let mut mon = LiveIoMonitor::new();
        let s1 = mon.sample_from_records(
            &[
                (100, "Google Chrome".into(), 1000, 2000),
                (101, "Google Chrome Helper (GPU)".into(), 500, 3000),
                (200, "Xcode".into(), 4000, 8000),
            ],
            1,
        );
        assert_eq!(s1.apps.len(), 2);
        assert_eq!(s1.procs.len(), 3);
        assert_eq!(s1.unreadable_procs, 1);
        assert_eq!(s1.apps[0].name, "Xcode");
        assert_eq!(s1.apps[1].name, "Google Chrome");
        assert_eq!(s1.apps[1].process_count, 2);
        assert_eq!(s1.apps[1].write_bytes_total, 5000);

        std::thread::sleep(std::time::Duration::from_millis(60));
        let s2 = mon.sample_from_records(
            &[
                (100, "Google Chrome".into(), 1000, 2000),
                (101, "Google Chrome Helper (GPU)".into(), 500, 50_000),
                (200, "Xcode".into(), 4000, 8000),
            ],
            0,
        );
        assert_eq!(s2.apps[0].name, "Google Chrome");
        assert!(s2.apps[0].write_bytes_per_sec > 0);
    }
}
