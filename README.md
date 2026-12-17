# Cendre

**Analyseur de stockage natif pour Arch Linux** écrit en Rust : répond rapidement à « *qu'est-ce qui remplit mon disque, et à quel programme cela appartient-il ?* ».

Cendre combine un scanner parallèle `statx` + `getdents64`, un catalogue de sources Arch Linux, une attribution par programme en 5 couches, un historique de croissance (`redb`), une interface graphique `egui`/`eframe`, et un helper privilégié D-Bus + Polkit pour les actions système sûres.

---

## Fonctionnalités principales

- **Scanner parallèle rapide** (`cendre-core`) : parcours sans résolution de chemin complet (`openat` + `RawDir` + `statx` avec `AT_SYMLINK_NOFOLLOW | AT_STATX_DONT_SYNC`), déduplication des liens durs (`stx_nlink > 1`), détection des montages via `/proc/self/mountinfo` (compatible sous-volumes btrfs), fichiers creux (taille allouée vs apparente) et fichiers supprimés encore ouverts (`/proc/*/fd`).
- **15+ détecteurs Arch Linux** (`cendre-sources`) : artefacts `*/target/` Cargo, caches Cargo/Rustup, `/var/cache/pacman/pkg`, builds AUR (`paru`/`yay`), paquets orphelins (`pacman -Qtdq`), journal systemd, coredumps regroupés par binaire fautif, caches navigateurs, Flatpak (OSTree dédupliqué), Docker (socket `/run/docker.sock` / `docker system df`), Podman, snapshots btrfs (`qgroups` exclusifs), images VM (`*.qcow2`), corbeille XDG, autres caches dev (`npm`, `pip`, `uv`, `sccache`, `blender`, `godot`, `go-build`, `gradle`), et fichiers fantômes ouverts.
- **Attribution en 5 couches** :
  1. Base locale pacman (`/var/lib/pacman/local`) — *Certaine*
  2. Sources Arch connues — *Certaine*
  3. Marqueurs de projet (`Cargo.toml`, `CACHEDIR.TAG`, `package.json`, `.git`, etc.) — *Forte*
  4. Chemins XDG (`~/.cache`, `~/.config`, `~/.local/share`, `~/.var/app`) avec table d'alias configurable (`~/.config/cendre/aliases.toml`) — *Moyenne*
  5. Créateurs observés par le démon optionnel `fanotify` — *Observée*
- **Persistance et croissance** (`cendre-index`) : rechargement instantané du dernier instantané compressé `zstd`, suivi de l'historique dans `redb` pour identifier ce qui a grossi depuis le scan précédent.
- **Nettoyage sûr** (`cendre-helper` + Polkit) : simulation obligatoire (`--dry-run`), commande exacte affichée avant confirmation, protection des fichiers système et paquets pacman, corbeille XDG par défaut et journal d'audit `~/.local/state/cendre/actions.log`.
- **Surveillance en direct** : débits `cgroups v2` (`io.stat`), `/proc/<pid>/io`, et flux optionnel `fanotify`.

*(Note : Cendre ne réimplémente pas la recherche de doublons ; utilisez `czkawka-gui` en complément.)*

---

## Compilation et installation

### Via Cargo

```bash
cargo build --release --workspace
```

Les trois binaires générés se trouvent dans `target/release/` :
- `cendre` (CLI)
- `cendre-gui` (interface graphique `egui`)
- `cendre-helper` (service D-Bus privilégié + démon `fanotify` optionnel)

### Empaquetage Arch Linux

Les fichiers Arch complets (PKGBUILD, hook libalpm `PostTransaction`, unités systemd, configuration D-Bus, politique Polkit et lanceur `.desktop`) sont fournis dans [`packaging/arch/`](packaging/arch/PKGBUILD).

---

## Utilisation CLI (`cendre`)

```bash
# Scanner un dossier ou / (compatible -x par défaut)
cendre scan /
cendre scan / --save                 # Enregistre l'instantané zstd et l'historique redb
cendre scan /usr --json-ncdu         # Export JSON compatible ncdu v1

# Tableau de bord des sources Arch détectées
cendre sources /

# Attribution par programme (5 couches)
cendre programs /
cendre programs / --cached           # Lecture instantanée depuis le cache

# Croissance depuis le scan précédent
cendre growth /

# Fichiers supprimés encore ouverts par un processus
cendre open-deleted

# Activité d'écriture en direct (cgroups v2 + /proc/<pid>/io + fanotify)
cendre live --interval 2 --count 5

# Nettoyage sûr (toujours simulé par défaut)
cendre clean --list
cendre clean journal_vacuum          # Affiche la commande exacte et le gain estimé
cendre clean journal_vacuum --execute
```

## Interface graphique (`cendre-gui`)

```bash
cendre-gui [CHEMIN]
```

Cinq onglets : **Sources**, **Programmes**, **Arborescence** (+ treemap squarified interactif et marquage vers la corbeille), **Croissance** (diff et courbes temporelles), et **En direct** (rafraîchi uniquement lorsque l'onglet est affiché ; 0 % CPU au repos).

## Service privilégié et démon optionnel

```bash
# Activer le helper D-Bus à la demande (Polkit auth_admin_keep)
sudo systemctl enable --now cendre-helper.service

# Optionnel : activer la surveillance fanotify continue
sudo systemctl enable --now cendre-fanotify.service
```

## Banc de performance

```bash
./scripts/bench.sh /usr
```

Vérifie la cohérence avec `du -xs --block-size=1` (écart < 1 %) et compare les temps avec `dua` / `gdu` via `hyperfine` s'ils sont installés.

## Documentation

Voir [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) pour les détails internes, les diagrammes et les garanties de sécurité.
