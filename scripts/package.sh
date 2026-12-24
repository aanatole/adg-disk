#!/usr/bin/env bash
# Construit adg-disk.app, l'image disque .dmg et l'archive portable .tar.gz sur macOS.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

out="${1:-dist}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)
arch=$(uname -m)
target="${2:-}"

if [[ -n "$target" ]]; then
    cargo build --release --locked --workspace --target "$target"
    bin_dir="target/$target/release"
    label="${target}"
else
    cargo build --release --locked --workspace
    bin_dir="target/release"
    case "$arch" in
        arm64) label="aarch64-apple-darwin" ;;
        x86_64) label="x86_64-apple-darwin" ;;
        *) label="$arch-apple-darwin" ;;
    esac
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app="$work/adg-disk.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp packaging/macos/Info.plist "$app/Contents/Info.plist"
cp packaging/macos/adg-disk.svg "$app/Contents/Resources/adg-disk.svg"
install -m755 "$bin_dir/adg-disk-gui" "$app/Contents/MacOS/adg-disk-gui"
install -m755 "$bin_dir/adg-disk" "$app/Contents/MacOS/adg-disk"

if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$app"
fi

dmg_stage="$work/dmg"
mkdir -p "$dmg_stage"
cp -R "$app" "$dmg_stage/"
ln -s /Applications "$dmg_stage/Applications"
if command -v hdiutil >/dev/null 2>&1; then
    hdiutil create -volname "adg-disk" -srcfolder "$dmg_stage" -ov -format UDZO \
        "$out/adg-disk-v$version-$label.dmg"
fi

pkg="$work/adg-disk-v$version-$label"
mkdir -p "$pkg"
cp -R "$app" "$pkg/"
install -m755 "$bin_dir/adg-disk" "$pkg/adg-disk"
install -m755 scripts/install.sh "$pkg/install.sh"
cp README.md LICENSE* "$pkg/"
tar -C "$work" -czf "$out/adg-disk-v$version-$label.tar.gz" "adg-disk-v$version-$label"
ls -l "$out"
