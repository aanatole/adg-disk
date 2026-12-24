#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MODE="user"

if [[ "${1:-}" == "--system" ]]; then
    MODE="system"
elif [[ "${1:-}" == "--help" || "${1:-}" == "-h" ]]; then
    cat <<'EOF'
Installation d'adg-disk pour macOS

Usage:
  ./install.sh            Installe adg-disk dans ~/.local/bin et adg-disk.app dans ~/Applications
  ./install.sh --system   Installe adg-disk dans /usr/local/bin et adg-disk.app dans /Applications
EOF
    exit 0
fi

if [[ "$MODE" == "user" ]]; then
    BIN_DIR="$HOME/.local/bin"
    APP_DIR="$HOME/Applications"
else
    BIN_DIR="/usr/local/bin"
    APP_DIR="/Applications"
fi

mkdir -p "$BIN_DIR" "$APP_DIR"
install -m755 "$SCRIPT_DIR/adg-disk" "$BIN_DIR/adg-disk"
rm -rf "$APP_DIR/adg-disk.app"
cp -R "$SCRIPT_DIR/adg-disk.app" "$APP_DIR/adg-disk.app"

echo "adg-disk installé :"
echo "  CLI : $BIN_DIR/adg-disk"
echo "  GUI : $APP_DIR/adg-disk.app"
echo "Note : vérifiez que $BIN_DIR est dans votre PATH."
echo "Pour une lecture complète de ~/Library et ~/.Trash, accordez l'Accès complet au disque."
