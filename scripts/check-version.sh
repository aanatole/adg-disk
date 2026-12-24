#!/usr/bin/env bash
# Vérifie que Cargo.toml, packaging/macos/Info.plist et CHANGELOG.md portent la même version,
# ainsi que le tag Git s'il est fourni.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

cargo_version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)
plist_short=$(grep -A1 'CFBundleShortVersionString' packaging/macos/Info.plist | sed -n 's/.*<string>\([^<]*\)<\/string>.*/\1/p')
plist_build=$(grep -A1 '<key>CFBundleVersion</key>' packaging/macos/Info.plist | sed -n 's/.*<string>\([^<]*\)<\/string>.*/\1/p')

fail() {
    echo "Erreur : $1" >&2
    exit 1
}

[[ -n "$cargo_version" ]] || fail "version absente de Cargo.toml"
[[ "$plist_short" == "$cargo_version" ]] || fail "Info.plist CFBundleShortVersionString ($plist_short) diffère de Cargo.toml ($cargo_version)"
[[ "$plist_build" == "$cargo_version" ]] || fail "Info.plist CFBundleVersion ($plist_build) diffère de Cargo.toml ($cargo_version)"
grep -qF "## [$cargo_version]" CHANGELOG.md || fail "CHANGELOG.md n'a pas de section $cargo_version"
if [[ $# -gt 0 && "$1" != "v$cargo_version" ]]; then
    fail "le tag $1 ne correspond pas à la version $cargo_version"
fi
echo "Version $cargo_version cohérente."
