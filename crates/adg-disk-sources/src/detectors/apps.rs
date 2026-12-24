//! Détecteurs applicatifs macOS : navigateurs, Docker/OrbStack/Colima, Podman, VM, Mail/Messages, corbeille.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use adg_disk_core::{Confidence, parse_size};

use super::dev::collect_paths_finding;
use super::{DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding};

/// Caches des navigateurs macOS (Safari, Chrome, Firefox, Brave, Arc, Edge, Chromium).
pub struct BrowsersDetector;

impl SourceDetector for BrowsersDetector {
    fn id(&self) -> &'static str {
        "browsers"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let caches = ctx.home.join("Library/Caches");
        let candidates = [
            (
                "Safari",
                ctx.home
                    .join("Library/Containers/com.apple.Safari/Data/Library/Caches"),
            ),
            ("Google Chrome", caches.join("Google/Chrome")),
            ("Firefox", caches.join("Firefox")),
            ("Brave Browser", caches.join("BraveSoftware/Brave-Browser")),
            ("Arc", caches.join("company.thebrowser.Browser")),
            ("Microsoft Edge", caches.join("Microsoft Edge")),
            ("Chromium", caches.join("Chromium")),
        ];
        collect_paths_finding(
            self.id(),
            "Caches navigateurs",
            "navigateurs",
            SourceCategory::Browser,
            &candidates,
            Some("Purge du cache (navigateur fermé)"),
            Some("user_cache_trash"),
            ctx,
        )
    }
}

/// Docker Desktop, OrbStack et Colima sur macOS.
pub struct DockerDetector;

impl SourceDetector for DockerDetector {
    fn id(&self) -> &'static str {
        "docker"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let sockets = [
            ctx.home.join(".docker/run/docker.sock"),
            ctx.home.join(".orbstack/run/docker.sock"),
            ctx.home.join(".colima/default/docker.sock"),
            ctx.sys_path("/var/run/docker.sock"),
        ];

        let mut items = Vec::new();
        let mut total_bytes = 0u64;

        for sock in &sockets {
            if let Some(df_json) = query_docker_socket(sock)
                && let Some((sum, parsed_items)) = parse_docker_socket_df(&df_json)
            {
                total_bytes = sum;
                items = parsed_items;
                break;
            }
        }

        let mut query_issue = None;
        if items.is_empty() {
            match ctx.query("docker", &["system", "df", "--format", "{{json .}}"]) {
                Ok(out) => {
                    if let Some((sum, parsed_items)) = parse_container_df_lines(&out.stdout) {
                        total_bytes = sum;
                        items = parsed_items;
                    }
                }
                Err(issue) => query_issue = issue,
            }
        }

        let disk_candidates = [
            (
                "Docker.raw",
                ctx.home
                    .join("Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw"),
            ),
            (
                "OrbStack",
                ctx.home
                    .join("Library/Group Containers/HUAQ24HBR6.dev.orbstack"),
            ),
            ("Colima", ctx.home.join(".colima")),
        ];

        let mut paths = Vec::new();
        let mut denied = false;
        if items.is_empty() {
            for (label, path) in disk_candidates {
                if !path.exists() {
                    continue;
                }
                let (alloc, app, d) = ctx.measure_path(&path);
                denied |= d;
                if alloc == 0 && !d {
                    continue;
                }
                total_bytes = total_bytes.saturating_add(alloc);
                paths.push(path.clone());
                items.push(SourceDetailItem {
                    label: label.to_string(),
                    path: Some(path),
                    allocated_bytes: alloc,
                    apparent_bytes: app,
                });
            }
        } else {
            for (_, path) in disk_candidates {
                if path.exists() {
                    paths.push(path);
                }
            }
        }

        if total_bytes == 0 && !denied && items.is_empty() {
            return None;
        }

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Docker / OrbStack / Colima".to_string(),
            program: "docker".to_string(),
            category: SourceCategory::Container,
            allocated_bytes: total_bytes,
            apparent_bytes: total_bytes,
            paths,
            items,
            recommended_action: Some("docker system prune / docker builder prune".to_string()),
            action_id: Some("docker_prune".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: if denied {
                Some("Lecture partielle du disque virtuel Docker".to_string())
            } else {
                query_issue
            },
        })
    }
}

fn query_docker_socket(sock_path: &PathBuf) -> Option<String> {
    if !sock_path.exists() {
        return None;
    }
    let mut stream = UnixStream::connect(sock_path).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(800)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(800)))
        .ok()?;
    stream
        .write_all(b"GET /system/df HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf).ok()?;
    let (_, body) = buf.split_once("\r\n\r\n")?;
    Some(body.to_string())
}

fn parse_docker_socket_df(body: &str) -> Option<(u64, Vec<SourceDetailItem>)> {
    let val: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
    let mut total = 0u64;
    let mut items = Vec::new();
    if let Some(images) = val.get("Images").and_then(|v| v.as_array()) {
        let sum: u64 = images
            .iter()
            .filter_map(|i| i.get("Size").and_then(|s| s.as_u64()))
            .sum();
        total = total.saturating_add(sum);
        items.push(SourceDetailItem {
            label: format!("Images ({})", images.len()),
            path: None,
            allocated_bytes: sum,
            apparent_bytes: sum,
        });
    }
    if let Some(volumes) = val.get("Volumes").and_then(|v| v.as_array()) {
        let sum: u64 = volumes
            .iter()
            .filter_map(|v| {
                v.get("UsageData")
                    .and_then(|u| u.get("Size"))
                    .and_then(|s| s.as_i64())
                    .filter(|&s| s > 0)
                    .map(|s| s as u64)
            })
            .sum();
        total = total.saturating_add(sum);
        items.push(SourceDetailItem {
            label: format!("Volumes ({})", volumes.len()),
            path: None,
            allocated_bytes: sum,
            apparent_bytes: sum,
        });
    }
    if let Some(cache) = val.get("BuildCache").and_then(|v| v.as_array()) {
        let sum: u64 = cache
            .iter()
            .filter_map(|c| c.get("Size").and_then(|s| s.as_u64()))
            .sum();
        total = total.saturating_add(sum);
        items.push(SourceDetailItem {
            label: format!("BuildCache ({})", cache.len()),
            path: None,
            allocated_bytes: sum,
            apparent_bytes: sum,
        });
    }
    if items.is_empty() {
        None
    } else {
        Some((total, items))
    }
}

fn parse_container_df_lines(output: &str) -> Option<(u64, Vec<SourceDetailItem>)> {
    let mut total = 0u64;
    let mut items = Vec::new();
    for line in output.lines() {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        let label = val
            .get("Type")
            .and_then(|v| v.as_str())
            .unwrap_or("Conteneurs")
            .to_string();
        let size_str = val.get("Size").and_then(|v| v.as_str()).unwrap_or("0B");
        let bytes = parse_size(size_str).unwrap_or(0);
        total = total.saturating_add(bytes);
        items.push(SourceDetailItem {
            label,
            path: None,
            allocated_bytes: bytes,
            apparent_bytes: bytes,
        });
    }
    if items.is_empty() {
        None
    } else {
        Some((total, items))
    }
}

/// Podman Machine sur macOS (`~/.local/share/containers/podman`).
pub struct PodmanDetector;

impl SourceDetector for PodmanDetector {
    fn id(&self) -> &'static str {
        "podman"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            (
                "Podman machines",
                ctx.home.join(".local/share/containers/podman"),
            ),
            (
                "Podman storage",
                ctx.home.join(".local/share/containers/storage"),
            ),
        ];
        collect_paths_finding(
            self.id(),
            "Podman",
            "podman",
            SourceCategory::Container,
            &candidates,
            Some("podman system prune"),
            Some("podman_prune"),
            ctx,
        )
    }
}

/// Machines virtuelles macOS (UTM, Parallels, VMware Fusion, Lima, `~/VMs`).
pub struct VmImagesDetector;

impl SourceDetector for VmImagesDetector {
    fn id(&self) -> &'static str {
        "vm_images"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            (
                "UTM",
                ctx.home
                    .join("Library/Containers/com.utmapp.UTM/Data/Documents"),
            ),
            ("Parallels", ctx.home.join("Parallels")),
            ("VMware Fusion", ctx.home.join("Virtual Machines.localized")),
            ("Lima", ctx.home.join(".lima")),
            ("VMs", ctx.home.join("VMs")),
        ];
        collect_paths_finding(
            self.id(),
            "Machines virtuelles (UTM, Parallels, VMware, Lima)",
            "virtualisation",
            SourceCategory::Virtualization,
            &candidates,
            Some("Compacter les images disque inutilisées"),
            Some("qcow2_compact"),
            ctx,
        )
    }
}

/// Pièces jointes Apple Messages et téléchargements Mail.
pub struct AppleAppCachesDetector;

impl SourceDetector for AppleAppCachesDetector {
    fn id(&self) -> &'static str {
        "apple_messages_mail"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = [
            (
                "Pièces jointes Messages",
                ctx.home.join("Library/Messages/Attachments"),
            ),
            (
                "Téléchargements Mail",
                ctx.home
                    .join("Library/Containers/com.apple.mail/Data/Library/Mail Downloads"),
            ),
        ];
        collect_paths_finding(
            self.id(),
            "Messages & Mail (pièces jointes)",
            "Messages / Mail",
            SourceCategory::Desktop,
            &candidates,
            Some("Gérer via Réglages Système > Stockage"),
            None,
            ctx,
        )
    }
}

/// Corbeille macOS (`~/.Trash`).
pub struct TrashDetector;

impl SourceDetector for TrashDetector {
    fn id(&self) -> &'static str {
        "trash"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let trash_dir = ctx.home.join(".Trash");
        if !trash_dir.is_dir() {
            return None;
        }
        let (alloc, app, denied) = ctx.measure_path(&trash_dir);
        if alloc == 0 && !denied {
            return None;
        }
        let count = fs::read_dir(&trash_dir)
            .map(|e| e.flatten().count())
            .unwrap_or(0);

        Some(SourceFinding {
            id: self.id().to_string(),
            name: format!("Corbeille ({count} élément(s))"),
            program: "Finder".to_string(),
            category: SourceCategory::Desktop,
            allocated_bytes: alloc,
            apparent_bytes: app,
            paths: vec![trash_dir.clone()],
            items: vec![SourceDetailItem {
                label: "~/.Trash".to_string(),
                path: Some(trash_dir),
                allocated_bytes: alloc,
                apparent_bytes: app,
            }],
            recommended_action: Some("Vider la corbeille".to_string()),
            action_id: Some("trash_empty".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: if denied {
                Some("Accès complet au disque requis pour mesurer ~/.Trash".to_string())
            } else {
                None
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppRegistry;
    use crate::command::SystemCommandRunner;

    #[test]
    fn detects_browsers_apple_caches_and_trash() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");

        let chrome = home.join("Library/Caches/Google/Chrome");
        let messages = home.join("Library/Messages/Attachments");
        let trash = home.join(".Trash");
        fs::create_dir_all(&chrome).unwrap();
        fs::create_dir_all(&messages).unwrap();
        fs::create_dir_all(&trash).unwrap();
        fs::write(chrome.join("cache.dat"), vec![1u8; 20 * 1024]).unwrap();
        fs::write(messages.join("photo.heic"), vec![2u8; 16 * 1024]).unwrap();
        fs::write(trash.join("old.dmg"), vec![3u8; 32 * 1024]).unwrap();

        let apps = AppRegistry::default();
        let runner = SystemCommandRunner::default();
        let ctx = DetectorContext {
            root: tmp.path().join("root"),
            home,
            apps: &apps,
            tree: None,
            runner: &runner,
            include_open_deleted: false,
        };

        assert!(BrowsersDetector.detect(&ctx).unwrap().allocated_bytes >= 20 * 1024);
        assert!(AppleAppCachesDetector.detect(&ctx).unwrap().allocated_bytes >= 16 * 1024);
        assert!(TrashDetector.detect(&ctx).unwrap().allocated_bytes >= 32 * 1024);
    }
}
