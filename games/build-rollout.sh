#!/bin/bash
# Builds ROLLOUT: the game, its disc folder, a burnable ISO
# and a store package.
#
#   games/build-rollout.sh [OUT_DIR]     (default: dist/rollout)
#
# Output:
#   OUT/disc/          the disc's files (usable directly with --bay-a)
#   OUT/Rollout.iso    ISO 9660 image to burn to a CD-R/RW
#   store/rollout/     the store's copy (set STORE to put it elsewhere)
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(cd .. && pwd)
OUT=$(realpath -m "${1:-$ROOT/dist/rollout}")
HOST=x86_64-unknown-linux-gnu

cargo build --release -p rollout
rm -rf "$OUT/disc"
mkdir -p "$OUT/disc"
cargo run -q --release -p assets --target $HOST -- rollout "$OUT/disc"
cp target/wasm32-unknown-unknown/release/rollout.wasm "$OUT/disc/GAME.WASM"
cat > "$OUT/disc/TANDEM.TOML" <<'TOML'
title = "ROLLOUT"
id = "rollout"
publisher = "Intella Studios"
year = 2004
version = "1.0"
entry = "GAME.WASM"
flag = "both"
genre = "Arcade"
blurb = "A chrome marble, a neon track that never ends, and one life. Steer through holes, blocks and gaps; every zone is faster. How far can you roll?"
art = "ART/ICON.PNG"
TOML
(cd "$ROOT" && cargo run -q --release -p tandem-sdk -- master "$OUT/disc" "$OUT/Rollout.iso" ROLLOUT)
if [ -z "${NO_STORE:-}" ]; then
  STORE=$(realpath -m "${STORE:-$ROOT/store}")
  rm -f "$STORE"/rollout/*.tpkg
  (cd "$ROOT" && cargo run -q --release -p tandem-sdk -- package "$OUT/disc" "$STORE")
  (cd "$ROOT" && cargo run -q --release -p tandem-sdk -- index "$STORE")
fi
echo "built $OUT"
