#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MODE="user"

if [[ "${1:-}" == "--system" ]]; then
    MODE="system"
elif [[ "${1:-}" == "--help" || "${1:-}" == "-h" ]]; then
    cat <<'EOF'
Installation de hdg-disk depuis l'archive portable

Usage:
  ./install.sh            Installe hdg-disk et hdg-disk-gui dans ~/.local (sans root)
  ./install.sh --system   Installe tout le système (binaires, helper D-Bus, Polkit, systemd, hook pacman)
EOF
    exit 0
fi

if [[ "$MODE" == "user" ]]; then
    BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
    APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
    install -Dm755 "$SCRIPT_DIR/bin/hdg-disk" "$BIN_DIR/hdg-disk"
    install -Dm755 "$SCRIPT_DIR/bin/hdg-disk-gui" "$BIN_DIR/hdg-disk-gui"
    install -Dm644 "$SCRIPT_DIR/packaging/arch/hdg-disk.desktop" "$APP_DIR/hdg-disk.desktop"
    install -Dm644 "$SCRIPT_DIR/packaging/arch/hdg-disk.svg" "$ICON_DIR/hdg-disk.svg"
    echo "hdg-disk installé dans $BIN_DIR (hdg-disk, hdg-disk-gui)."
    echo "Vérifiez que $BIN_DIR est dans votre PATH."
    echo "Pour installer aussi hdg-disk-helper (D-Bus + Polkit + hook pacman), lancez : sudo ./install.sh --system"
else
    if [[ "$(id -u)" -ne 0 ]]; then
        exec sudo "$0" --system
    fi
    install -Dm755 "$SCRIPT_DIR/bin/hdg-disk" /usr/bin/hdg-disk
    install -Dm755 "$SCRIPT_DIR/bin/hdg-disk-gui" /usr/bin/hdg-disk-gui
    install -Dm755 "$SCRIPT_DIR/bin/hdg-disk-helper" /usr/lib/hdg-disk/hdg-disk-helper
    install -dm755 /var/lib/hdg-disk
    if [[ ! -f /etc/hdg-disk/helper.conf ]]; then
        install -Dm644 "$SCRIPT_DIR/packaging/arch/helper.conf" /etc/hdg-disk/helper.conf
    fi
    install -Dm644 "$SCRIPT_DIR/packaging/arch/90-hdg-disk-pacman.hook" /usr/share/libalpm/hooks/90-hdg-disk-pacman.hook
    install -Dm644 "$SCRIPT_DIR/packaging/arch/hdg-disk-helper.service" /usr/lib/systemd/system/hdg-disk-helper.service
    install -Dm644 "$SCRIPT_DIR/packaging/arch/io.github.hdg_zero.Disk.conf" /usr/share/dbus-1/system.d/io.github.hdg_zero.Disk.conf
    install -Dm644 "$SCRIPT_DIR/packaging/arch/io.github.hdg_zero.Disk.service" /usr/share/dbus-1/system-services/io.github.hdg_zero.Disk.service
    install -Dm644 "$SCRIPT_DIR/packaging/arch/io.github.hdg-zero.disk.policy" /usr/share/polkit-1/actions/io.github.hdg-zero.disk.policy
    install -Dm644 "$SCRIPT_DIR/packaging/arch/hdg-disk.desktop" /usr/share/applications/hdg-disk.desktop
    install -Dm644 "$SCRIPT_DIR/packaging/arch/hdg-disk.svg" /usr/share/icons/hicolor/scalable/apps/hdg-disk.svg
    install -Dm644 "$SCRIPT_DIR/README.md" /usr/share/doc/hdg-disk/README.md
    echo "hdg-disk installé sur le système (/usr/bin/hdg-disk, hdg-disk-gui, /usr/lib/hdg-disk/hdg-disk-helper)."
fi
