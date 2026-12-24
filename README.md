<div align="center">

<img src="packaging/macos/adg-disk.svg" alt="Logo adg-disk" width="96" />

# adg-disk

**Gestionnaire de stockage natif pour macOS**  
*Qu'est-ce qui remplit mon Mac — et à quelle application cela appartient-il ?*

[![CI](https://img.shields.io/github/actions/workflow/status/aanatole/adg-disk/ci.yml?branch=main&style=flat-square&label=CI&labelColor=000000&color=8297a6)](https://github.com/aanatole/adg-disk/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/aanatole/adg-disk?style=flat-square&label=Version&labelColor=000000&color=8297a6)](https://github.com/aanatole/adg-disk/releases)
![macOS](https://img.shields.io/badge/macOS-13%2B_Apple_Silicon_%2F_Intel-8297a6?style=flat-square&labelColor=000000&logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-2024-8297a6?style=flat-square&labelColor=000000&logo=rust&logoColor=white)
![Licence](https://img.shields.io/badge/Licence-MIT%20%2F%20Apache--2.0-8297a6?style=flat-square&labelColor=000000)

</div>

---

## Aperçu rapide

**adg-disk** est un fork adapté à 100 % pour **macOS** (Apple Silicon & Intel) sans démon permanent. Il combine :

- **Scanner parallèle POSIX/APFS** (`open` / `fdopendir` / `readdir` / `fstatat` + repli `jwalk`), déduplication des liens durs, mesure alloué vs apparent, gestion des **firmlinks APFS** (`/System/Volumes/Data`) et exclusion des volumes système / snapshots Time Machine.
- **Détecteurs macOS** : Xcode (DerivedData, Archives, DeviceSupport, CoreSimulator), Homebrew (cache & dépendances inutilisées `brew autoremove`), sauvegardes iOS/iPadOS, journaux macOS, `DiagnosticReports`, snapshots locaux Time Machine (`tmutil`), fichiers supprimés encore ouverts (`lsof +L1`), navigateurs (Safari, Chrome, Firefox, Brave, Arc, Edge, Chromium), Docker Desktop / OrbStack / Colima, Podman, VMs (UTM, Parallels, VMware Fusion, Lima), pièces jointes Messages & Mail, Cargo/Rustup, SwiftPM, CocoaPods, et Corbeille (`~/.Trash`).
- **Attribution en 4 couches** :
  1. Bundles `.app` (`Contents/Info.plist`), formules/casks Homebrew et reçus Apple (`/var/db/receipts`).
  2. Sources connues (détecteurs ci-dessus).
  3. Marqueurs de projet (`Cargo.toml`, `Package.swift`, `.xcodeproj`, `package.json`, `.git`, `CACHEDIR.TAG`…).
  4. Chemins `~/Library/*`, `/Library/*` et `~/.cache/*` avec table d'alias configurable (`~/Library/Application Support/adg-disk/aliases.toml`).
- **Volumes APFS & santé SMART** via `diskutil` (`-plist`), `smartctl -j -a` (optionnel, via `brew install smartmontools`) et `lsof` (mode démo : `ADG_DISK_DEMO_VOLUMES=1`).
- **I/O en direct** via `libproc` (`proc_pid_rusage`) avec regroupement des processus `Helper`.
- **Nettoyage sûr sans démon** : simulation à blanc par défaut, protection stricte des zones macOS (`/System`, `/Applications`, `/opt/homebrew`, `~/Library/Keychains`, dossiers personnels majeurs…), Corbeille native macOS (`~/.Trash` / `.Trashes/<uid>`), journal d'audit JSONL (`~/Library/Logs/adg-disk/actions.log`), et élévation ponctuelle (`sudo` en CLI, `osascript` en GUI) sur liste blanche fermée.

---

## Installation

### Compiler depuis les sources

```bash
git clone https://github.com/aanatole/adg-disk.git
cd adg-disk
cargo build --release --locked --workspace
```

### Construire le bundle `adg-disk.app` et le `.dmg` (sur macOS)

```bash
./scripts/package.sh dist
```

Une formule Homebrew est également fournie dans `packaging/macos/adg-disk.rb`.

> **Accès complet au disque** : pour mesurer l'intégralité de `~/Library/Messages`, `~/Library/Mail`, `MobileSync/Backup` et `~/.Trash`, accordez l'autorisation *Accès complet au disque* à votre terminal et à `adg-disk.app` dans *Réglages Système > Confidentialité et sécurité*.

---

## Utilisation CLI

```bash
adg-disk scan ~ --top 10
adg-disk scan / --save                 # Sauvegarde l'instantané zstd + historique redb
adg-disk scan ~ --json-ncdu            # Export JSON compatible ncdu v1
adg-disk sources /
adg-disk programs ~ --cached
adg-disk growth /
adg-disk open-deleted                  # lsof -nP +L1
adg-disk live --interval 2 --count 5   # libproc proc_pid_rusage
adg-disk refresh-app-index

adg-disk volumes
adg-disk mount PHOTOS
adg-disk unlock ARCHIVES
adg-disk eject disk4
adg-disk health --refresh

adg-disk clean --list
adg-disk clean xcode_derived_data_clean
adg-disk clean brew_cleanup --execute
adg-disk clean move_to_trash --path ~/Library/Caches/exemple --execute
```

Pour essayer les volumes sans toucher à vos disques :

```bash
./scripts/demo-volumes.sh cargo run -p adg-disk-cli -- volumes
./scripts/demo-volumes.sh cargo run -p adg-disk-gui
```

---

## Licence

Distribué sous double licence **MIT** ([LICENSE-MIT](LICENSE-MIT)) ou **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE)).
