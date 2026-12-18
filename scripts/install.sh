#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MODE="user"

if [[ "${1:-}" == "--system" ]]; then
    MODE="system"
elif [[ "${1:-}" == "--help" || "${1:-}" == "-h" ]]; then
    cat <<'EOF'
Installation de Cendre depuis l'archive portable

Usage:
  ./install.sh            Installe cendre et cendre-gui dans ~/.local (sans root)
  ./install.sh --system   Installe tout le système (binaires, helper D-Bus, Polkit, systemd, hook pacman)
EOF
    exit 0
fi

if [[ "$MODE" == "user" ]]; then
    BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
    APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
    install -Dm755 "$SCRIPT_DIR/bin/cendre" "$BIN_DIR/cendre"
    install -Dm755 "$SCRIPT_DIR/bin/cendre-gui" "$BIN_DIR/cendre-gui"
    install -Dm644 "$SCRIPT_DIR/packaging/arch/cendre.desktop" "$APP_DIR/cendre.desktop"
    install -Dm644 "$SCRIPT_DIR/packaging/arch/cendre.svg" "$ICON_DIR/cendre.svg"
    echo "Cendre installé dans $BIN_DIR (cendre, cendre-gui)."
    echo "Vérifiez que $BIN_DIR est dans votre PATH."
    echo "Pour installer aussi cendre-helper (D-Bus + Polkit + hook pacman), lancez : sudo ./install.sh --system"
else
    if [[ "$(id -u)" -ne 0 ]]; then
        exec sudo "$0" --system
    fi
    install -Dm755 "$SCRIPT_DIR/bin/cendre" /usr/bin/cendre
    install -Dm755 "$SCRIPT_DIR/bin/cendre-gui" /usr/bin/cendre-gui
    install -Dm755 "$SCRIPT_DIR/bin/cendre-helper" /usr/lib/cendre/cendre-helper
    install -dm755 /var/lib/cendre
    if [[ ! -f /etc/cendre/helper.conf ]]; then
        install -Dm644 "$SCRIPT_DIR/packaging/arch/helper.conf" /etc/cendre/helper.conf
    fi
    install -Dm644 "$SCRIPT_DIR/packaging/arch/90-cendre-pacman.hook" /usr/share/libalpm/hooks/90-cendre-pacman.hook
    install -Dm644 "$SCRIPT_DIR/packaging/arch/cendre-helper.service" /usr/lib/systemd/system/cendre-helper.service
    rm -f /usr/lib/systemd/system/cendre-fanotify.service
    install -Dm644 "$SCRIPT_DIR/packaging/arch/org.cendre.Helper.conf" /usr/share/dbus-1/system.d/org.cendre.Helper.conf
    install -Dm644 "$SCRIPT_DIR/packaging/arch/org.cendre.Helper.service" /usr/share/dbus-1/system-services/org.cendre.Helper.service
    install -Dm644 "$SCRIPT_DIR/packaging/arch/org.cendre.helper.policy" /usr/share/polkit-1/actions/org.cendre.helper.policy
    install -Dm644 "$SCRIPT_DIR/packaging/arch/cendre.desktop" /usr/share/applications/cendre.desktop
    install -Dm644 "$SCRIPT_DIR/packaging/arch/cendre.svg" /usr/share/icons/hicolor/scalable/apps/cendre.svg
    install -Dm644 "$SCRIPT_DIR/README.md" /usr/share/doc/cendre/README.md
    echo "Cendre installé sur le système (/usr/bin/cendre, cendre-gui, /usr/lib/cendre/cendre-helper)."
fi
