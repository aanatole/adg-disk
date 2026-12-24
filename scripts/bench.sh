#!/usr/bin/env bash
set -euo pipefail

TARGET="${1:-/Applications}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
BIN="$ROOT_DIR/target/release/adg-disk"

if [[ ! -x "$BIN" ]]; then
    echo "Compilation de adg-disk-cli en release..."
    cargo build --release -p adg-disk-cli --manifest-path "$ROOT_DIR/Cargo.toml"
fi

echo "=== Vérification de précision sur $TARGET ==="
if [[ "$(uname -s)" == "Darwin" ]]; then
    DU_BYTES=$(du -xsk "$TARGET" 2>/dev/null | awk '{print $1 * 1024}' || true)
else
    DU_BYTES=$(du -xs --block-size=1 "$TARGET" 2>/dev/null | awk '{print $1}' || true)
fi
"$BIN" scan "$TARGET" --top 5

SCAN_JSON_BYTES=$("$BIN" scan "$TARGET" --json-ncdu | python3 -c '
import json, sys
data = json.load(sys.stdin)
def sum_dir(node):
    if isinstance(node, list):
        return node[0].get("dsize", 0)
    return node.get("dsize", 0)
print(sum_dir(data[3]))
')

python3 - "$DU_BYTES" "$SCAN_JSON_BYTES" <<'PY'
import sys
du_b = int(sys.argv[1])
ce_b = int(sys.argv[2])
diff_pct = abs(du_b - ce_b) / max(du_b, 1) * 100.0
print(f"du : {du_b} octets | adg-disk : {ce_b} octets | écart : {diff_pct:.3f}%")
if diff_pct > 1.0:
    print("ERREUR : écart > 1 %", file=sys.stderr)
    sys.exit(1)
PY

if command -v hyperfine >/dev/null 2>&1; then
    echo "=== Banc de performance hyperfine sur $TARGET ==="
    CMDS=("$BIN scan $TARGET --top 1 >/dev/null")
    command -v dua >/dev/null 2>&1 && CMDS+=("dua aggregate $TARGET >/dev/null")
    command -v gdu >/dev/null 2>&1 && CMDS+=("gdu -np $TARGET >/dev/null")
    hyperfine --warmup 1 "${CMDS[@]}"
else
    echo "hyperfine non installé ; mesure simple :"
    time "$BIN" scan "$TARGET" --top 1 >/dev/null
fi
