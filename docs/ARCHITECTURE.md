# Architecture d'adg-disk (macOS)

**adg-disk** est un gestionnaire de stockage natif en Rust dédié à **macOS** (Apple Silicon & Intel). Il fonctionne entièrement en espace utilisateur, sans démon permanent.

## Découpage en crates

| Crate | Rôle |
| --- | --- |
| `adg-disk-core` | Scanner parallèle POSIX (`open`/`fdopendir`/`readdir`/`fstatat`, repli `jwalk`), gestion des montages et firmlinks APFS (`getfsstat`), arbre arène compact (`<= 56` o/nœud), `diff`, export `ncdu`, `lsof +L1` |
| `adg-disk-sources` | Registre d'applications `.app` (`Info.plist`), Homebrew (`Cellar`/`Caskroom`) et reçus Apple ; 17 détecteurs macOS ; résolution `~/Library` / `/Library` / `~/.cache` ; attribution en 4 couches ; I/O temps réel `libproc` ; nettoyage sûr, Corbeille macOS et élévation ponctuelle (`sudo` / `osascript`) |
| `adg-disk-index` | Instantanés `postcard` + `zstd` (magic `ADGD`), cache du registre d'applications et historique transactionnel `redb` (`~/Library/Application Support/adg-disk`) |
| `adg-disk-volumes` | Client `diskutil` (`list`/`info`/`apfs list` en `-plist`), santé SMART via `smartctl -j -a`, processus bloquants via `lsof`, mode démo en mémoire (`ADG_DISK_DEMO_VOLUMES=1`) |
| `adg-disk-cli` | Binaire `adg-disk` (`scan`, `sources`, `programs`, `growth`, `live`, `clean`, `open-deleted`, `refresh-app-index`, `volumes`, `mount`, `unmount`, `unlock`, `lock`, `eject`, `health`) |
| `adg-disk-gui` | Interface graphique `egui`/`eframe` (`adg-disk-gui`), 6 vues (Sources, Programmes, Arborescence + Treemap, Croissance, En direct, Volumes), polices macOS et filtrage `-psn_*` |

## Gestion des firmlinks APFS

Sur macOS Catalina+, le système est monté en lecture seule sur `/` tandis que les données utilisateur vivent sur `/System/Volumes/Data` et apparaissent sous `/Users`, `/Applications`, `/Library`, etc. via des firmlinks.

- `adg-disk-core::mounts::MountTable` ignore `/System/Volumes/Data` lors d'un scan de `/` afin d'éviter tout double-comptage.
- En mode `-x`, un répertoire portant le `st_dev` du volume Data apparié au même conteneur APFS que `/` est traversé normalement.
- `/Volumes`, `/dev`, `/System/Volumes/{VM,Preboot,Update,Hardware,Recovery,...}` et les montages Time Machine sont exclus.

## Sécurité et nettoyage sûr

- Catalogue fermé de 16 actions typées (`CleanupActionId`), simulation obligatoire avant exécution.
- Protection stricte des chemins système (`/System`, `/Applications`, `/opt/homebrew`, `/usr/local`, `/Library/LaunchDaemons`…), des secrets (`~/.ssh`, `~/Library/Keychains`, `~/Library/Cookies`…), des dossiers majeurs utilisateur (`~/Library`, `~/Documents`, etc.) et des fichiers appartenant à une app/formule indexée.
- Aucune commande shell libre : l'élévation ponctuelle (`sudo` en CLI, `osascript` `with administrator privileges` en GUI) n'accepte que `tm_thin_snapshots` sans chemin libre.
- Journal d'audit JSONL dans `~/Library/Logs/adg-disk/actions.log`.
