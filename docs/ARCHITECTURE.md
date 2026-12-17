# Architecture de Cendre

**Cendre** est un analyseur de stockage natif en Rust conçu pour Arch Linux, qui combine un parcours disque parallèle (`getdents64` + `statx`), une attribution par programme en 5 couches, un index persistant (`zstd` + `redb`), une interface `egui`/`eframe` réactive et un helper privilégié isolé via D-Bus et Polkit.

## Vue d'ensemble et frontière de privilèges

```mermaid
flowchart LR
    subgraph User["Espace utilisateur (sans privilèges root)"]
        CLI["cendre-cli (cendre)"]
        GUI["cendre-gui (eframe/egui)"]
        CORE["cendre-core (scanner statx, arbre arène)"]
        SRC["cendre-sources (pacman, 15 détecteurs, 5 couches, cleanup)"]
        IDX["cendre-index (snapshots zstd, historique redb)"]
        CLI --> CORE
        CLI --> SRC
        CLI --> IDX
        GUI --> CORE
        GUI --> SRC
        GUI --> IDX
    end

    subgraph Root["Helper privilégié restreint"]
        HELPER["cendre-helper (root)"]
        POLKIT["Polkit (auth_admin_keep)"]
        FAN["fanotify (optionnel)"]
        HELPER --> POLKIT
        HELPER --> FAN
    end

    CLI -- "D-Bus org.cendre.Helper" --> HELPER
    GUI -- "D-Bus org.cendre.Helper" --> HELPER
    FAN -- "Créateurs observés" --> IDX
```

Seul `cendre-helper` tourne avec privilèges root (activable à la demande via D-Bus). L'interface graphique et l'analyseur restent entièrement dans l'espace utilisateur.

## Découpage en crates

| Crate | Rôle | Privilèges |
| --- | --- | --- |
| `cendre-core` | Scanner `statx` + `getdents64` (`crossbeam-deque`), repli `jwalk`, `io_uring` optionnel, arbre compact, `mountinfo`, diff, export `ncdu`, `/proc/*/fd` | Utilisateur |
| `cendre-sources` | Base locale pacman (`/var/lib/pacman/local`), 15 détecteurs Arch + `open_deleted`, marqueurs de projet, résolution XDG, attribution 5 couches, `cgroups v2` / `/proc/<pid>/io`, catalogue de nettoyage sûr | Utilisateur |
| `cendre-index` | Instantanés `postcard` + `zstd` (< 300 ms au démarrage), base transactionnelle `redb` (historique scans, répertoires, propriétaires, créateurs observés) | Utilisateur |
| `cendre-helper` | Service D-Bus `zbus` (`org.cendre.Helper`) protégé par Polkit avec liste blanche fermée d'actions + démon `fanotify` optionnel | Root restreint |
| `cendre-cli` | Binaire `cendre` (`scan`, `sources`, `programs`, `growth`, `live`, `clean`, `open-deleted`, `refresh-pacman-index`) | Utilisateur |
| `cendre-gui` | Binaire `cendre-gui` (`egui`/`eframe`, 0 % CPU au repos, 5 vues + treemap squarified + modale de confirmation + journal) | Utilisateur |

## Modèle mémoire de l'arbre (`ScanTree`)

- `nodes: Vec<Node>` avec indices `NodeId(u32)` (`<= 56` octets par nœud).
- `names: Vec<u8>` : arène d'octets contiguë évitant des millions de `String` sur le tas.
- Invariant structurel `parent < child` : permet l'agrégation ascendante en une seule passe inverse.
- Déduplication des liens durs via une table sharded `(dev, ino)` interrogée uniquement lorsque `stx_nlink > 1`.
- Mesure systématique de la taille allouée (`stx_blocks * 512`) à côté de la taille apparente (`stx_size`), essentielle pour les fichiers creux (`qcow2`, swapfiles).

## Attribution par programme en 5 couches

| Couche | Mécanisme | Confiance |
| --- | --- | --- |
| 1. Paquets | Lecture directe de `/var/lib/pacman/local/*/{desc,files}` | Certaine |
| 2. Sources connues | 15 détecteurs Arch (cargo, pacman, AUR, journald, coredump, Docker, Podman, Flatpak, snapper/qgroups, VM, navigateurs, corbeille…) | Certaine |
| 3. Marqueurs projet | `CACHEDIR.TAG`, `Cargo.toml`, `package.json`, `.git`, `pyproject.toml`, `go.mod`, `project.godot`, `CMakeLists.txt` | Forte |
| 4. Chemins XDG | `~/.cache/<x>`, `~/.config/<x>`, `~/.local/share/<x>`, `~/.var/app/<id>` via table d'alias + `.desktop` + `/usr/bin` | Moyenne |
| 5. Observation | Démon `fanotify` (`FAN_REPORT_DFID_NAME`) enregistrant le processus/paquet créateur dans `redb` | Observée |

L'agrégation par propriétaire additionne uniquement la taille propre de chaque nœud (`node.allocated_bytes - sum(children.allocated_bytes)`), garantissant que la somme des propriétaires + orphelins égale exactement le total du scan sans double comptage.

## Sécurité et nettoyage sûr

- Aucun appel shell libre ni chemin libre dans `cendre-helper` : API D-Bus fermée aux seules 6 actions système (`PaccacheKeep2`, `JournalVacuum`, `CoredumpClean`, `DockerPrune`, `PacmanOrphansRemove`, `SnapperDeleteOld`), authentification Polkit sur `SimulateAction`, `ExecuteAction`, `GetRootSourceStats` et `GetRecentFanotifyEvents`, et accès D-Bus limité à `root` et au groupe `wheel`.
- Garde `is_protected_path` refusant tout chemin relatif ou contenant `.` / `..`, sans jamais canonicaliser le dernier composant (un lien symbolique vers un projet n'expose jamais sa cible), interdisant `/`, `/usr`, `/etc`, `/opt`, `/boot`, `/root`, `/var/lib`, `/home` d'autrui, les fichiers appartenant à un paquet pacman et la suppression fichier par fichier dans `/.snapshots` ou `/timeshift-btrfs`.
- Un seul processus `cendre-helper` configuré par `/etc/cendre/helper.conf` (`CENDRE_FANOTIFY=1`), écrivant l'état partagé dans `/var/lib/cendre/` (lisible par les utilisateurs, filtré par UID). Note : le durcissement systemd et les actions privilèges restent à valider sur une VM Arch réelle.
- Vérification préalable qu'aucun processus cible (Firefox, Chromium, VS Code…) ne tourne avant de toucher son cache.
- Déplacement réversible vers la corbeille FreeDesktop XDG (`~/.local/share/Trash`) par défaut ; journal d'audit JSONL dans `~/.local/state/cendre/actions.log`.

## Risques et parades

| Risque | Parade implémentée |
| --- | --- |
| Quotas btrfs désactivés | Détection d'échec de `btrfs qgroup show`, repli mesuré et note explicite vers `btrfs quota enable` / `btrfs filesystem du` |
| Débordement de file `fanotify` | Gestion explicite de `FAN_Q_OVERFLOW` : incrément du compteur, événement `OVERFLOW_RESCAN_NEEDED` et invitation au rescan |
| Surface d'attaque du helper root | API D-Bus fermée sans chemin libre + vérification Polkit `auth_admin_keep` |
| Heuristique XDG imparfaite | Badge de confiance visible + éditeur d'alias utilisateur dans `~/.config/cendre/aliases.toml` |
