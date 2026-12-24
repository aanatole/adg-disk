<div align="center">

<img src="packaging/arch/cendre.svg" alt="Logo Cendre" width="96" />

# Cendre

**Analyseur de stockage natif pour Arch Linux**  
*Qu'est-ce qui remplit mon disque — et à quel programme cela appartient-il ?*

[![CI](https://github.com/hdg-zero/Cendre/actions/workflows/ci.yml/badge.svg)](https://github.com/hdg-zero/Cendre/actions/workflows/ci.yml)
[![Release](https://github.com/hdg-zero/Cendre/actions/workflows/release.yml/badge.svg)](https://github.com/hdg-zero/Cendre/actions/workflows/release.yml)
![Arch Linux](https://img.shields.io/badge/Arch_Linux-x86__64-1793D1?logo=arch-linux&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-2024_Edition-orange?logo=rust)
![Licence](https://img.shields.io/badge/Licence-MIT%20%2F%20Apache--2.0-green)

[Télécharger](#-téléchargement--installation) · [Vue d'ensemble](#-pourquoi-cendre-) · [Attribution](#-attribution-en-5-couches) · [CLI](#-utilisation-cli) · [GUI](#-interface-graphique-cendre-gui) · [Sécurité](#-nettoyage-sûr--services)

</div>

---

## ⚡ Aperçu rapide

Les analyseurs classiques (`ncdu`, `dua`, `gdu`, `baobab`) répondent à *« quel dossier est gros ? »*. **Cendre** répond en quelques secondes à *« quel programme ou poste Arch en est propriétaire, qu'est-ce qui a grossi depuis hier, et comment nettoyer sans risque ? »*.

```text
$ cendre scan /usr --top 5
Cendre — /usr (1.76 Gio en 122 ms | 48058 inodes, 6 liens durs dédupliqués, 0 erreurs)
Alloué : 1.76 Gio | Apparent : 1.68 Gio

Alloué       Apparent     Part   Barre                Chemin
1004 Mio     983 Mio       55.7% ██████████░░░░░░░░ /usr/lib
471 Mio      467 Mio       26.2% █████░░░░░░░░░░░░░ /usr/lib/x86_64-linux-gnu
459 Mio      400 Mio       25.4% █████░░░░░░░░░░░░░ /usr/share

$ cendre sources /
Sources Arch détectées : 4 (10.6 Gio au total)

Alloué       Catégorie      Source                             Action
6.32 Gio     Développement  Artefacts Cargo (target/)          cargo clean (par projet)
2.29 Gio     Développement  Autres caches dev (npm, pip…)      Purge ciblée / corbeille XDG
1.99 Gio     Développement  Caches Cargo & Rustup              cargo clean gc / rustup
16.0 Mio     Système        Journal systemd                    journalctl --vacuum-size=500M
```

---

## 📦 Téléchargement & Installation

Deux paquets prêts à l'emploi sont compilés automatiquement par la CI à chaque push sur `main` ([Actions](https://github.com/hdg-zero/Cendre/actions)) et à chaque version taguée ([Releases](https://github.com/hdg-zero/Cendre/releases)).

### 1. Paquet natif Arch Linux (`.pkg.tar.zst`) — *Recommandé*

Téléchargez `cendre-*-x86_64.pkg.tar.zst` depuis la dernière [Release](https://github.com/hdg-zero/Cendre/releases) (ou l'artefact `cendre-archlinux-pkg` d'un run [CI](https://github.com/hdg-zero/Cendre/actions/workflows/ci.yml)) :

```bash
sudo pacman -U cendre-*-x86_64.pkg.tar.zst
```

Le paquet installe automatiquement :
- `cendre` (`/usr/bin/cendre`) et `cendre-gui` (`/usr/bin/cendre-gui`) + entrée bureau `.desktop`
- `cendre-helper` (`/usr/lib/cendre/cendre-helper`) + conf D-Bus (groupe `wheel`) & politique Polkit (`auth_admin_keep`)
- L'unité systemd unique `cendre-helper.service` et `/etc/cendre/helper.conf` (fanotify désactivé par défaut)
- Le hook libalpm `90-cendre-pacman.hook` qui rafraîchit `/var/lib/cendre/pacman-db.zst` après chaque transaction `pacman`

### 2. Archive portable Linux x86_64 (`.tar.gz`)

Téléchargez `cendre-*-x86_64-linux.tar.gz`, extrayez et lancez le script d'installation inclus :

```bash
tar -xzf cendre-*-x86_64-linux.tar.gz
cd cendre-*

# Installation utilisateur sans root (~/.local/bin) :
./install.sh

# Ou installation système complète (avec helper D-Bus, Polkit, systemd, hook pacman) :
sudo ./install.sh --system
```

### 3. Compiler depuis les sources

```bash
git clone https://github.com/hdg-zero/Cendre.git
cd Cendre
cargo build --release --locked --workspace
```

---

## 🎯 Pourquoi Cendre ?

| Fonctionnalité | Ce que fait Cendre |
| :--- | :--- |
| **Scanner parallèle `statx`** | `openat` + `RawDir` (`getdents64`) + `statx` sur `crossbeam-deque` — pas de `PathBuf` par fichier, déduplication des liens durs (`stx_nlink > 1`), repli `jwalk`, option `--features io-uring`. |
| **Pièges Linux gérés** | Respecte `/proc/self/mountinfo` (sous-volumes **btrfs** inclus), distingue **alloué** (`st_blocks × 512`) et **apparent** (images `qcow2`), détecte les **fichiers supprimés encore ouverts** (`/proc/*/fd`). |
| **15+ détecteurs Arch** | `*/target/` Cargo, `~/.cargo`/`~/.rustup`, `/var/cache/pacman/pkg`, builds AUR (`paru`/`yay`), paquets orphelins, `journald`, `coredump` par binaire, navigateurs, Flatpak OSTree, Docker (socket), Podman, snapshots btrfs (`qgroups` exclusifs), VM `qcow2`, corbeille, `npm`/`pip`/`uv`/`sccache`/`blender`/`godot`. |
| **Instantanés & Croissance** | Rechargement instantané en **< 300 ms** au lancement (`postcard` + `zstd`), puis historique transactionnel `redb` pour voir **ce qui a grossi** entre deux scans, avec rétention automatique sur un an. |
| **Nettoyage sûr** | Simulation à blanc par défaut, exécution de la commande exacte affichée, blocage des fichiers système et des paquets pacman, corbeille FreeDesktop par défaut et journal d'audit. |
| **Surveillance en direct** | Débits `cgroups v2` (`io.stat`), `/proc/<pid>/io` et démon `fanotify` optionnel pour attraper les processus qui écrivent *maintenant*. |

> [!NOTE]
> Cendre ne réimplémente pas la recherche de fichiers en double : utilisez **`czkawka-gui`** en complément (proposé en dépendance optionnelle).

---

## 🧠 Attribution en 5 couches

Chaque octet est rattaché à la couche la plus fiable qui le reconnaît, avec un **badge de confiance** affiché dans la CLI et la GUI (sans double comptage : la somme des propriétaires + orphelins égale exactement 100 % du scan) :

| Couche | Mécanisme | Confiance | Couvre |
| :---: | :--- | :---: | :--- |
| **1** | Lecture directe de `/var/lib/pacman/local/*/{desc,files}` | 🟢 **Certaine** | `/usr`, `/etc`, `/opt` |
| **2** | 15+ détecteurs Arch (cargo, pacman, Docker, qgroups, journald…) | 🟢 **Certaine** | `/var`, conteneurs, VM, snapshots |
| **3** | Marqueurs (`CACHEDIR.TAG`, `Cargo.toml`, `package.json`, `.git`…) | 🔵 **Forte** | `target/`, `node_modules`, dépôts |
| **4** | Chemins XDG (`~/.cache`, `~/.config`, `~/.local/share`, `~/.var/app`) | 🟡 **Moyenne** | Données et caches utilisateur |
| **5** | Démon `fanotify` (`FAN_REPORT_DFID_NAME` → PID → exécutable → paquet) | 🟠 **Observée** | Tout fichier écrit depuis l'activation |

---

## 🏛️ Architecture & Sécurité

Seul le binaire restreint `cendre-helper` peut s'exécuter en `root` (à la demande via D-Bus + Polkit `auth_admin_keep`). La GUI `cendre-gui` et le scanner tournent **toujours en utilisateur**.

```mermaid
flowchart LR
    subgraph User["Espace utilisateur (sans root)"]
        CLI["cendre (CLI)"]
        GUI["cendre-gui (egui)"]
        CORE["cendre-core\nstatx • arbre arène • ncdu"]
        SRC["cendre-sources\npacman • 15 détecteurs • cleanup"]
        IDX["cendre-index\nzstd • redb"]
        CLI --> CORE & SRC & IDX
        GUI --> CORE & SRC & IDX
    end

    subgraph Root["Helper restreint (root)"]
        HELPER["cendre-helper\nAPI D-Bus whitelistée"]
        POLKIT["Polkit\nauth_admin_keep"]
        FAN["fanotify\n(démon optionnel)"]
        HELPER --- POLKIT
        HELPER --- FAN
    end

    CLI -- "D-Bus org.cendre.Helper" --> HELPER
    GUI -- "D-Bus org.cendre.Helper" --> HELPER
    HELPER -- "Créateurs observés, filtrés par UID" --> CLI & GUI
```

---

## 💻 Utilisation CLI

```bash
# Scanner un dossier ou / (équivalent -x activé par défaut)
cendre scan /
cendre scan / --save                 # Sauvegarde l'instantané zstd + l'historique redb
cendre scan /usr --json-ncdu         # Export JSON interopérable ncdu v1
cendre scan ~ --json --exclude ~/.cache   # Totaux et classement en JSON, sans un dossier

# Tableau de bord des sources Arch détectées
cendre sources /

# Attribution par programme (5 couches)
cendre programs /
cendre programs / --cached           # Lecture instantanée depuis le dernier instantané

# Ce qui a grossi depuis le scan précédent
cendre growth /

# Fichiers supprimés encore tenus ouverts par un processus (lsof +L1)
cendre open-deleted

# Écritures en direct (cgroups v2 + /proc/<pid>/io + fanotify)
cendre live --interval 2 --count 5

# Nettoyage sûr (toujours en simulation tant que --execute n'est pas passé)
cendre clean --list
cendre clean journal_vacuum
cendre clean journal_vacuum --execute
cendre clean paccache_keep2 --keep 3 # Versions conservées par paquet (2 par défaut)
cendre clean move_to_trash --path ~/.cache/exemple --execute
```

`sources`, `programs`, `growth` et `open-deleted` acceptent aussi `--json`. Codes de sortie : `0` succès, `1` erreur, nettoyage en échec ou données absentes (pas d'historique, pas de cache), `2` arguments invalides.

---

## 🖥️ Interface graphique (`cendre-gui`)

```bash
cendre-gui [CHEMIN]
```

| Onglet | Rôle |
| :--- | :--- |
| **Sources** | Cartes par catégorie Arch, filtres et boutons *Simuler / Nettoyer* avec modale de confirmation. |
| **Programmes** | Tableau virtualisé par propriétaire, badge de confiance, delta de croissance et éditeur d'alias XDG (`~/.config/cendre/aliases.toml`). |
| **Arborescence** | Exploration triée par taille allouée + marquage multiple style `dua`, conservé d'un scan à l'autre et traité en une seule confirmation + **Treemap squarified** interactif synchronisé. |
| **Croissance** | Comparateur entre scans passés (par programme et par dossier) + courbe multi-séries des principaux propriétaires. |
| **En direct** | Débits `cgroups v2` + `/proc/<pid>/io` (rafraîchis uniquement lorsque l'onglet est actif — **0 % CPU au repos**), flux `fanotify` et fichiers fantômes. |

---

## 🛡️ Nettoyage sûr & Services

- **Protection stricte** : refus de `/`, `/usr`, `/etc`, `/opt`, `/boot`, `/root`, `/var/lib`, des snapshots btrfs, du dossier personnel entier, de ses secrets (`~/.ssh`, `~/.gnupg`, `~/.password-store`, trousseaux), de tout fichier d'un paquet pacman, et de tout répertoire qui contient l'un d'eux.
- **Simulation fidèle** : la commande affichée est celle qui est exécutée. Une suite de commandes s'arrête au premier échec, et l'espace libéré est mesuré avant et après, ou lu dans la sortie de l'outil (Docker, Podman). Sans mesure fiable, Cendre affiche « inconnu » plutôt qu'une estimation.
- **Vérification des processus actifs** : bloque le nettoyage d'un cache navigateur/IDE tant que le programme tourne.
- **Réversible par défaut** : les suppressions utilisateur passent par la corbeille FreeDesktop, celle du dossier personnel (`~/.local/share/Trash`) ou celle du volume (`.Trash-$UID`). L'espace n'est récupéré qu'au vidage. `trash_empty` ne vide que la corbeille personnelle.
- **Paquets orphelins** : même définition que `pacman -Qdtq` ; une dépendance optionnelle d'un paquet installé n'est pas orpheline.
- **Snapshots snapper** : `snapper cleanup number` applique la rétention `NUMBER_LIMIT` de chaque configuration.
- **Journal d'audit** : chaque exécution, réussie ou non, est tracée dans `~/.local/state/cendre/actions.log`, et dans `/var/lib/cendre/actions.log` pour les actions du helper. Si le journal ne peut pas être écrit, le résultat est affiché avec un avertissement.
- **Confidentialité** : les créateurs observés par `fanotify` (`/var/lib/cendre/observed.zst`) ne sont lisibles que par root ; le helper ne transmet à chacun que ses fichiers et ceux du système.

Activer les services optionnels (sur Arch après installation du paquet) :

```bash
# Helper D-Bus pour le nettoyage système et la lecture des zones root
sudo systemctl enable --now cendre-helper.service

# Optionnel : activer aussi fanotify dans le même helper
echo 'CENDRE_FANOTIFY=1' | sudo tee /etc/cendre/helper.conf
sudo systemctl restart cendre-helper.service
```

---

<details>
<summary><b>📂 Structure du workspace, banc de performance & documentation technique</b></summary>

- `crates/cendre-core` : moteur `statx`/`getdents64`, arbre arène, `mountinfo`, diff, `ncdu`, `/proc/*/fd`.
- `crates/cendre-sources` : base pacman, 15 détecteurs, marqueurs, XDG, attribution 5 couches, `cgroups v2`, `cleanup`.
- `crates/cendre-index` : instantanés `zstd` + historique `redb`.
- `crates/cendre-helper` : service D-Bus `zbus`, Polkit et démon `fanotify`.
- `crates/cendre-cli` : binaire CLI `cendre`.
- `crates/cendre-gui` : binaire GUI `cendre-gui`.
- `packaging/arch/` : `PKGBUILD`, hook libalpm, unités systemd, D-Bus, Polkit, `.desktop`.
- `scripts/bench.sh` : compare `./scripts/bench.sh /usr` avec `du -xs --block-size=1` (écart vérifié : `0.000 %`) et lance `hyperfine` vs `dua` / `gdu`.
- [CHANGELOG.md](CHANGELOG.md) : historique des versions.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) : spécifications internes détaillées, risques et parades.

</details>

---

## 📄 Licence

Ce projet est distribué sous double licence, au choix :

- Licence **MIT** ([LICENSE-MIT](LICENSE-MIT))
- Licence **Apache 2.0** ([LICENSE-APACHE](LICENSE-APACHE))
