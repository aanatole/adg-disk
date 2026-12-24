#!/usr/bin/env bash
# Lance une commande avec des disques et volumes macOS simulés en mémoire.
# Exemple : scripts/demo-volumes.sh cargo run -p adg-disk-gui
set -euo pipefail

if [[ $# -eq 0 ]]; then
    echo "Usage : $0 <commande> [arguments...]" >&2
    exit 2
fi

ADG_DISK_DEMO_VOLUMES=1 exec "$@"
