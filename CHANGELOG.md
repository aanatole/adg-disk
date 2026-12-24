# Journal des modifications

Format [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/), versions selon [SemVer](https://semver.org/lang/fr/).

## [0.5.0] - 2026-12-24

### Modifié

- **Adaptation complète pour macOS** et renommage du projet en **adg-disk** (`aanatole/adg-disk`).
- Scanner parallèle POSIX/APFS (`opendir`/`readdir` + `fstatat` + repli `jwalk`), gestion des firmlinks APFS (`/System/Volumes/Data`) et exclusion des volumes système et snapshots Time Machine.
- Détection des fichiers supprimés encore ouverts via `lsof -nP +L1 -F pcnstDi`.
- Attribution en 4 couches macOS : bundles `.app` / formules & casks Homebrew / reçus Apple, sources connues macOS (Xcode, Homebrew, sauvegardes iOS, DiagnosticReports, Time Machine, Safari/Chrome/Firefox/Arc, Docker/OrbStack/Colima, Podman, UTM/Parallels/VMware/Lima, Messages/Mail, `~/.Trash`), marqueurs de projet (+ SwiftPM, CocoaPods, Xcode), et résolution `~/Library` / `/Library` / `~/.cache`.
- I/O temps réel via `libproc` (`proc_pid_rusage`) avec regroupement des processus Helper.
- Volumes et santé SMART via `diskutil` (`list -plist`, `info -plist`, `apfs list -plist`), `smartctl -j -a`, `lsof` et mode démo `ADG_DISK_DEMO_VOLUMES=1`.
- Corbeille native macOS (`~/.Trash` et `/Volumes/<vol>/.Trashes/<uid>`), élévation ponctuelle (`sudo` en CLI, `osascript` en GUI) sans démon permanent.
- Empaquetage macOS (`adg-disk.app`, `.dmg`, `.tar.gz`, formule Homebrew) et CI GitHub Actions sur `macos-15`.

### Supprimé

- Tout le code et l'empaquetage spécifiques Arch/Linux (`hdg-disk-helper`, D-Bus, Polkit, fanotify, `io_uring`, `statx`, `pacman`, `UDisks2`, `systemd`, `btrfs`/`snapper`, `PKGBUILD`).

## [0.4.0] - 2026-12-24

### Ajouté

- Onglet Volumes : disques et volumes suivis en temps réel, montage, déverrouillage LUKS, éjection, et analyse d'un volume en un clic.
- Santé des disques SMART et NVMe : température, usure, secteurs défectueux, heures de service et alertes.
- Commandes `volumes`, `mount`, `unmount`, `unlock`, `lock`, `eject` et `health`. `health` retourne le code 1 si un disque est défaillant.
- Un volume occupé indique quels programmes le retiennent.
- `scripts/demo-volumes.sh` : essai de la CLI et de la GUI avec des disques simulés.

### Modifié

- Le paquet dépend de `udisks2`.

### Corrigé

- La liste de l'Arborescence garde sa largeur quand le dossier est vide.

## [0.3.1] - 2026-12-24

### Ajouté

- Site de documentation interactif (`site/`), publié sur GitHub Pages : treemap, attribution d'un chemin, étapes d'un nettoyage, architecture et recherche de commandes.
- Audit des dépendances par `cargo-deny` : vulnérabilités, licences et provenance, à chaque changement et chaque semaine.
- Attestation de provenance des fichiers publiés (`gh attestation verify`).

### Modifié

- CI : les paquets ne sont plus construits à chaque fusion, seulement à la release ou quand l'empaquetage change. Une exécution dépassée est annulée, la documentation seule n'en lance aucune.
- Release : une seule compilation, dont sont tirés le paquet Arch et l'archive portable. Le tag doit correspondre à `Cargo.toml`, au `PKGBUILD` et à ce journal, d'où viennent les notes de version.
- L'archive portable est liée aux bibliothèques d'Arch.
- `jiff` remplace `chrono`, qui n'est plus maintenu (RUSTSEC-2026-0543).

### Corrigé

- L'onglet Croissance affiche les dates des scans à l'heure locale.

## [0.3.0] - 2026-12-24

### Modifié

- **Cendre devient hdg-disk.** Commandes `hdg-disk` et `hdg-disk-gui`, service `hdg-disk-helper`, nom D-Bus `io.github.hdg_zero.Disk`, actions Polkit `io.github.hdg-zero.disk.*`, variables `HDG_DISK_*`, dossiers `/etc/hdg-disk`, `/var/lib/hdg-disk` et `~/.config/hdg-disk`.
- Interface au thème « Verre noir » de hdg-hyprland, polices Inter et JetBrains Mono si elles sont installées, nouveau logo.
- Aucune reprise des données ni de la configuration de Cendre : désinstallez l'ancien paquet avant d'installer celui-ci.

### Supprimé

- Migration de l'historique des versions 0.1.

## [0.2.0] - 2026-12-24

### Ajouté

- `cendre scan --json` et `cendre scan --exclude CHEMIN` (répétable, incompatible avec `--save`).
- Codes de sortie documentés dans `cendre --help`.
- La couche d'attribution est affichée dans la croissance par programme.

### Corrigé

- Les gains ne sont plus des fractions forfaitaires : ils sont mesurés, lus dans la sortie de l'outil, ou affichés « inconnu ».
- Deux propriétaires de même nom dans des couches différentes ne s'écrasent plus dans l'historique.
- Une commande de mesure à la sortie volumineuse ne se bloque plus, et un délai dépassé est signalé dans les notes de la source.
- Un chemin contenant simplement « code » ou « chrome » n'est plus bloqué quand l'application tourne.
- `cendre … | head` se termine sans erreur interne.

### Modifié

- L'historique est limité à une trentaine de scans par racine, répartis sur un an. **Les scans plus anciens sont supprimés au premier enregistrement.**
- L'historique des versions 0.1 est migré à la première ouverture ; la version 0.1 ne verra plus les propriétaires migrés.
- `cargo_gc` exige `cargo-cache` et rappelle que Cargo purge son cache depuis la version 1.88.
- `cendre growth` et `cendre programs --cached` retournent le code 1 quand les données manquent.
- Dans le JSON du helper et du journal d'audit, `bytes_freed` et `estimated_bytes` peuvent être `null`.

## [0.1.7] - 2026-12-23

### Sécurité

- `observed.zst` n'est plus lisible par tous les utilisateurs. Le helper filtre les créateurs observés selon l'utilisateur appelant.
- Un processus terminé avant d'être identifié n'est plus attribué à root.
- `pkexec` ne lance que `/usr/lib/cendre/cendre-helper`, plus jamais un binaire voisin de l'exécutable courant.
- Un répertoire qui contient une zone protégée, un secret (`~/.ssh`, `~/.gnupg`…) ou des fichiers de paquets est refusé.

### Corrigé

- Une dépendance optionnelle d'un paquet installé n'est plus proposée à la désinstallation comme orpheline.
- La commande exécutée est celle de la simulation. `--keep` s'applique à `paccache` et est refusé ailleurs.
- La corbeille conserve les liens symboliques, les droits et les dates, utilise la corbeille du volume quand il diffère, n'écrase aucun homonyme et ne perd rien en cas d'échec.
- Les nettoyages Flatpak ne sont plus bloqués par la protection de `/var/lib/flatpak`.
- Une action réussie n'est plus annoncée en erreur quand le journal d'audit ne peut pas être écrit.
- GUI : toutes les marques sont traitées, et non la première seulement. Elles désignent les mêmes fichiers après un nouveau scan.
- GUI : cocher la suppression définitive met à jour la commande affichée, et un échec n'est plus présenté comme un succès.

### Modifié

- L'espace libéré est mesuré avant et après l'action. Une mise à la corbeille annonce 0 octet libéré jusqu'au vidage.
- Les snapshots snapper sont nettoyés par `snapper cleanup number`, selon `NUMBER_LIMIT`.
- Les échecs sont journalisés. Le helper écrit dans `/var/lib/cendre/actions.log`.
- `cendre clean --execute` retourne le code 1 si l'action échoue.
- Le cache pacman (`pacman-db.zst`) change de format et est recalculé au premier lancement.

## Versions antérieures

Voir les [versions publiées](https://github.com/hdg-zero/hdg-disk/releases).

[0.4.0]: https://github.com/hdg-zero/hdg-disk/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/hdg-zero/hdg-disk/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/hdg-zero/hdg-disk/compare/ab1fc84...v0.3.0
[0.2.0]: https://github.com/hdg-zero/hdg-disk/compare/v0.1.7...ab1fc84
[0.1.7]: https://github.com/hdg-zero/hdg-disk/compare/v0.1.6...v0.1.7
