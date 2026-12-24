#!/usr/bin/env bash
# Construit le paquet Arch et en extrait l'archive portable : une seule compilation pour les deux.
# À lancer sur Arch, en root dans un conteneur ou en utilisateur sur un poste.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

out=$(realpath -m "${1:-dist}")
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir -p "$out" "$work/build"
git -c safe.directory="$PWD" archive --format=tar.gz --prefix="hdg-disk-$version/" \
    -o "$work/build/hdg-disk-$version.tar.gz" HEAD
cp packaging/arch/PKGBUILD "$work/build/"

# makepkg refuse root : un utilisateur jetable construit à sa place.
if [[ "$(id -u)" -eq 0 ]]; then
    id builder &>/dev/null || useradd -m builder
    chmod 755 "$work"
    chown -R builder "$work/build"
    runuser -u builder -- bash -c "cd '$work/build' && HOME=/home/builder makepkg --noconfirm"
else
    (cd "$work/build" && makepkg --noconfirm)
fi

package=$(compgen -G "$work/build/hdg-disk-$version-*-x86_64.pkg.tar.zst")
cp "$package" "$out/"

name="hdg-disk-v$version-x86_64-linux"
mkdir -p "$work/root" "$work/$name/bin" "$work/$name/packaging"
tar -xf "$package" -C "$work/root"
install -m755 "$work/root/usr/bin/hdg-disk" "$work/root/usr/bin/hdg-disk-gui" \
    "$work/root/usr/lib/hdg-disk/hdg-disk-helper" "$work/$name/bin/"
cp -R packaging/arch "$work/$name/packaging/"
install -m755 scripts/install.sh "$work/$name/install.sh"
cp README.md LICENSE* "$work/$name/"
tar -C "$work" -czf "$out/$name.tar.gz" "$name"
ls -l "$out"
