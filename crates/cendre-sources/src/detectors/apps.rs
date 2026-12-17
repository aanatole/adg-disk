//! Détecteurs applicatifs : navigateurs, Flatpak, Docker, Podman, VM qcow2, corbeille.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use cendre_core::{Confidence, NodeId};

use super::dev::collect_paths_finding;
use super::{DetectorContext, SourceCategory, SourceDetailItem, SourceDetector, SourceFinding};

/// 8. Caches navigateurs (Firefox, Chromium, Chrome, Brave).
pub struct BrowsersDetector;

impl SourceDetector for BrowsersDetector {
    fn id(&self) -> &'static str {
        "browsers"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let mut candidates = vec![
            ("Firefox", ctx.home.join(".cache/mozilla")),
            ("Chromium", ctx.home.join(".cache/chromium")),
            ("Google Chrome", ctx.home.join(".cache/google-chrome")),
            ("Brave", ctx.home.join(".cache/BraveSoftware")),
        ];

        for browser in ["chromium", "google-chrome", "BraveSoftware"] {
            let sw = ctx
                .home
                .join(".config")
                .join(browser)
                .join("Default/Service Worker/CacheStorage");
            if sw.exists() {
                candidates.push(("Service Worker CacheStorage", sw));
            }
        }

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

/// 9. Flatpak (`/var/lib/flatpak`, `~/.local/share/flatpak`, `~/.var/app/*/cache`).
pub struct FlatpakDetector;

impl SourceDetector for FlatpakDetector {
    fn id(&self) -> &'static str {
        "flatpak"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let candidates = vec![
            (
                "Système (/var/lib/flatpak)",
                ctx.sys_path("/var/lib/flatpak"),
            ),
            (
                "Utilisateur (~/.local/share/flatpak)",
                ctx.home.join(".local/share/flatpak"),
            ),
        ];

        let var_app = ctx.home.join(".var/app");
        let mut finding = collect_paths_finding(
            self.id(),
            "Flatpak & caches d'applications",
            "flatpak",
            SourceCategory::Container,
            &candidates,
            Some("flatpak uninstall --unused"),
            Some("flatpak_unused"),
            ctx,
        );

        // Ajouter chaque `~/.var/app/<app-id>/cache` individuellement.
        if let Ok(entries) = fs::read_dir(&var_app) {
            for entry in entries.flatten() {
                let cache = entry.path().join("cache");
                if !cache.is_dir() {
                    continue;
                }
                let (alloc, app, _) = ctx.measure_path(&cache);
                if alloc == 0 {
                    continue;
                }
                let app_id = entry.file_name().to_string_lossy().into_owned();
                let entry_item = SourceDetailItem {
                    label: format!("cache {app_id}"),
                    path: Some(cache.clone()),
                    allocated_bytes: alloc,
                    apparent_bytes: app,
                };
                match &mut finding {
                    Some(f) => {
                        f.allocated_bytes = f.allocated_bytes.saturating_add(alloc);
                        f.apparent_bytes = f.apparent_bytes.saturating_add(app);
                        f.paths.push(cache);
                        f.items.push(entry_item);
                    }
                    None => {
                        finding = Some(SourceFinding {
                            id: self.id().to_string(),
                            name: "Flatpak & caches d'applications".to_string(),
                            program: "flatpak".to_string(),
                            category: SourceCategory::Container,
                            allocated_bytes: alloc,
                            apparent_bytes: app,
                            paths: vec![cache],
                            items: vec![entry_item],
                            recommended_action: Some("flatpak uninstall --unused".to_string()),
                            action_id: Some("flatpak_unused".to_string()),
                            confidence: Confidence::Certain,
                            requires_root: false,
                            notes: Some("OSTree dédupliqué par liens durs".to_string()),
                        });
                    }
                }
            }
        }
        finding
    }
}

/// 10. Docker (`/var/lib/docker`, socket `/run/docker.sock` ou `docker system df`).
pub struct DockerDetector;

impl SourceDetector for DockerDetector {
    fn id(&self) -> &'static str {
        "docker"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let docker_dir = ctx.sys_path("/var/lib/docker");
        let mut items = Vec::new();
        let mut total_bytes = 0u64;

        // 1. Essayer l'API Unix socket Docker directement si accessible.
        if let Some(df_json) = query_docker_socket(&ctx.sys_path("/run/docker.sock"))
            && let Some((sum, parsed_items)) = parse_docker_socket_df(&df_json)
        {
            total_bytes = sum;
            items = parsed_items;
        }

        // 2. Repli via `docker system df --format '{{json .}}'`
        if items.is_empty()
            && let Some(out) = ctx
                .runner
                .run("docker", &["system", "df", "--format", "{{json .}}"])
            && out.success()
            && let Some((sum, parsed_items)) = parse_container_df_lines(&out.stdout)
        {
            total_bytes = sum;
            items = parsed_items;
        }

        // 3. Repli lecture disque.
        let mut denied = false;
        if items.is_empty() && docker_dir.exists() {
            let (alloc, app, d) = ctx.measure_path(&docker_dir);
            denied = d;
            total_bytes = alloc;
            if alloc > 0 || denied {
                items.push(SourceDetailItem {
                    label: "/var/lib/docker".to_string(),
                    path: Some(docker_dir.clone()),
                    allocated_bytes: alloc,
                    apparent_bytes: app,
                });
            }
        }

        if total_bytes == 0 && !denied && items.is_empty() {
            return None;
        }

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Docker".to_string(),
            program: "docker".to_string(),
            category: SourceCategory::Container,
            allocated_bytes: total_bytes,
            apparent_bytes: total_bytes,
            paths: if docker_dir.exists() {
                vec![docker_dir]
            } else {
                Vec::new()
            },
            items,
            recommended_action: Some("docker system prune / docker builder prune".to_string()),
            action_id: Some("docker_prune".to_string()),
            confidence: Confidence::Certain,
            requires_root: true,
            notes: if denied {
                Some("Accès complet via root ou groupe docker".to_string())
            } else {
                None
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
                    .and_then(|s| s.as_u64())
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
            label: format!("Build cache ({})", cache.len()),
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

fn parse_container_df_lines(stdout: &str) -> Option<(u64, Vec<SourceDetailItem>)> {
    let mut total = 0u64;
    let mut items = Vec::new();
    for line in stdout.lines() {
        let Ok(obj) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        let kind = obj
            .get("Type")
            .and_then(|v| v.as_str())
            .unwrap_or("Conteneurs");
        let size_str = obj.get("Size").and_then(|v| v.as_str()).unwrap_or("0B");
        let bytes = parse_si_or_iec_size(size_str).unwrap_or(0);
        total = total.saturating_add(bytes);
        items.push(SourceDetailItem {
            label: kind.to_string(),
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

fn parse_si_or_iec_size(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let num: f64 = s[..split].parse().ok()?;
    let unit = s[split..].trim().to_ascii_uppercase();
    let mult = match unit.as_str() {
        "" | "B" => 1.0,
        "KB" | "K" => 1_000.0,
        "KIB" => 1024.0,
        "MB" | "M" => 1_000_000.0,
        "MIB" => 1024.0 * 1024.0,
        "GB" | "G" => 1_000_000_000.0,
        "GIB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((num * mult) as u64)
}

/// 11. Podman (`~/.local/share/containers/storage`).
pub struct PodmanDetector;

impl SourceDetector for PodmanDetector {
    fn id(&self) -> &'static str {
        "podman"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let storage = ctx.home.join(".local/share/containers/storage");
        let mut items = Vec::new();
        let mut total = 0u64;

        if let Some(out) = ctx
            .runner
            .run("podman", &["system", "df", "--format", "{{json .}}"])
            && out.success()
            && let Some((sum, parsed)) = parse_container_df_lines(&out.stdout)
        {
            total = sum;
            items = parsed;
        }

        if items.is_empty() && storage.exists() {
            let (alloc, app, _) = ctx.measure_path(&storage);
            if alloc > 0 {
                total = alloc;
                items.push(SourceDetailItem {
                    label: "containers/storage".to_string(),
                    path: Some(storage.clone()),
                    allocated_bytes: alloc,
                    apparent_bytes: app,
                });
            }
        }

        if items.is_empty() {
            return None;
        }

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Podman".to_string(),
            program: "podman".to_string(),
            category: SourceCategory::Container,
            allocated_bytes: total,
            apparent_bytes: total,
            paths: if storage.exists() {
                vec![storage]
            } else {
                Vec::new()
            },
            items,
            recommended_action: Some("podman system prune".to_string()),
            action_id: Some("podman_prune".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: None,
        })
    }
}

/// 13. Machines virtuelles (`*.qcow2`, libvirt).
pub struct VirtualMachinesDetector;

impl SourceDetector for VirtualMachinesDetector {
    fn id(&self) -> &'static str {
        "virtual_machines"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let dirs = [
            ctx.sys_path("/var/lib/libvirt/images"),
            ctx.home.join(".local/share/libvirt/images"),
        ];
        let mut items = Vec::new();
        let mut paths = Vec::new();
        let mut total_alloc = 0u64;
        let mut total_app = 0u64;

        for dir in &dirs {
            if !dir.exists() {
                continue;
            }
            let (alloc, app, _) = ctx.measure_path(dir);
            if alloc > 0 || app > 0 {
                total_alloc = total_alloc.saturating_add(alloc);
                total_app = total_app.saturating_add(app);
                paths.push(dir.clone());
                items.push(SourceDetailItem {
                    label: dir.to_string_lossy().into_owned(),
                    path: Some(dir.clone()),
                    allocated_bytes: alloc,
                    apparent_bytes: app,
                });
            }
        }

        // Repérer aussi les fichiers `*.qcow2` hors des dossiers libvirt via l'arbre scanné.
        if let Some(tree) = ctx.tree {
            for idx in 0..tree.nodes.len() {
                let id = NodeId(idx as u32);
                let node = tree.nodes[idx];
                if node.kind == cendre_core::FileKind::File
                    && tree.node_name(id).ends_with(".qcow2")
                {
                    let p = tree.node_path(id);
                    if !dirs.iter().any(|d| p.starts_with(d)) {
                        total_alloc = total_alloc.saturating_add(node.allocated_bytes);
                        total_app = total_app.saturating_add(node.apparent_bytes);
                        paths.push(p.clone());
                        items.push(SourceDetailItem {
                            label: tree.node_name(id),
                            path: Some(p),
                            allocated_bytes: node.allocated_bytes,
                            apparent_bytes: node.apparent_bytes,
                        });
                    }
                }
            }
        }

        if items.is_empty() {
            return None;
        }

        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Machines virtuelles (qcow2 / libvirt)".to_string(),
            program: "libvirt / qemu".to_string(),
            category: SourceCategory::Virtualization,
            allocated_bytes: total_alloc,
            apparent_bytes: total_app,
            paths,
            items,
            recommended_action: Some("qemu-img convert (compactage, VM arrêtée)".to_string()),
            action_id: Some("qcow2_compact".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: Some(
                "Images creuses : taille allouée différente de la taille apparente".to_string(),
            ),
        })
    }
}

/// 14. Corbeille XDG (`~/.local/share/Trash`).
pub struct TrashDetector;

impl SourceDetector for TrashDetector {
    fn id(&self) -> &'static str {
        "trash"
    }

    fn detect(&self, ctx: &DetectorContext<'_>) -> Option<SourceFinding> {
        let trash = ctx.home.join(".local/share/Trash");
        if !trash.exists() {
            return None;
        }
        let (alloc, app, _) = ctx.measure_path(&trash);
        if alloc == 0 && app == 0 {
            return None;
        }
        Some(SourceFinding {
            id: self.id().to_string(),
            name: "Corbeille utilisateur".to_string(),
            program: "corbeille".to_string(),
            category: SourceCategory::Desktop,
            allocated_bytes: alloc,
            apparent_bytes: app,
            paths: vec![trash.clone()],
            items: vec![SourceDetailItem {
                label: "~/.local/share/Trash".to_string(),
                path: Some(trash),
                allocated_bytes: alloc,
                apparent_bytes: app,
            }],
            recommended_action: Some("Vider la corbeille".to_string()),
            action_id: Some("trash_empty".to_string()),
            confidence: Confidence::Certain,
            requires_root: false,
            notes: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::{CommandOutput, CommandRunner};
    use crate::pacman::PacmanDb;

    struct MockContainerRunner;
    impl CommandRunner for MockContainerRunner {
        fn run(&self, program: &str, _args: &[&str]) -> Option<CommandOutput> {
            match program {
                "docker" => Some(CommandOutput {
                    status_code: 0,
                    stdout: r#"{"Type":"Images","Size":"2.5GB"}
{"Type":"Build Cache","Size":"500MB"}"#
                        .to_string(),
                    stderr: String::new(),
                }),
                "podman" => Some(CommandOutput {
                    status_code: 0,
                    stdout: r#"{"Type":"Images","Size":"1GiB"}"#.to_string(),
                    stderr: String::new(),
                }),
                _ => None,
            }
        }
    }

    #[test]
    fn detects_browsers_flatpak_docker_podman_vm_and_trash() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let home = tmp.path().join("home");
        fs::create_dir_all(home.join(".cache/mozilla")).unwrap();
        fs::write(home.join(".cache/mozilla/cache.dat"), vec![1u8; 16 * 1024]).unwrap();

        fs::create_dir_all(home.join(".var/app/org.gimp.GIMP/cache")).unwrap();
        fs::write(
            home.join(".var/app/org.gimp.GIMP/cache/tile.bin"),
            vec![2u8; 16 * 1024],
        )
        .unwrap();

        fs::create_dir_all(home.join(".local/share/Trash/files")).unwrap();
        fs::write(
            home.join(".local/share/Trash/files/old.iso"),
            vec![3u8; 32 * 1024],
        )
        .unwrap();

        let vm_dir = root.join("var/lib/libvirt/images");
        fs::create_dir_all(&vm_dir).unwrap();
        fs::write(vm_dir.join("arch.qcow2"), vec![4u8; 16 * 1024]).unwrap();

        let db = PacmanDb::default();
        let runner = MockContainerRunner;
        let ctx = DetectorContext {
            root,
            home,
            pacman: &db,
            tree: None,
            runner: &runner,
            include_open_deleted: false,
        };

        assert!(BrowsersDetector.detect(&ctx).unwrap().allocated_bytes >= 16 * 1024);
        assert!(FlatpakDetector.detect(&ctx).unwrap().allocated_bytes >= 16 * 1024);
        assert_eq!(
            DockerDetector.detect(&ctx).unwrap().allocated_bytes,
            3_000_000_000
        );
        assert_eq!(
            PodmanDetector.detect(&ctx).unwrap().allocated_bytes,
            1024 * 1024 * 1024
        );
        assert!(
            VirtualMachinesDetector
                .detect(&ctx)
                .unwrap()
                .allocated_bytes
                >= 16 * 1024
        );
        assert!(TrashDetector.detect(&ctx).unwrap().allocated_bytes >= 32 * 1024);
    }
}
