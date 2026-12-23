# Journal des modifications

Format [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/), versions selon [SemVer](https://semver.org/lang/fr/).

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

Voir les [versions publiées](https://github.com/hdg-zero/Cendre/releases).

[0.1.7]: https://github.com/hdg-zero/Cendre/compare/v0.1.6...v0.1.7
