#!/bin/bash
# Builds Lumen Prix: the game, its disc folder, a burnable ISO and a store
# package.
#
#   games/build-lumenprix.sh [OUT_DIR]     (default: dist/lumenprix)
#
# Output:
#   OUT/disc/                    the disc's files (usable directly with --bay-a)
#   OUT/LumenPrix.iso            ISO 9660 image to burn to a CD-R/RW
#   OUT/store/lumenprix.tpkg     store package (the same files, LZ-packed)
#   OUT/store/lumenprix.toml     store catalogue entry
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(cd .. && pwd)
OUT=$(realpath -m "${1:-$ROOT/dist/lumenprix}")
HOST=x86_64-unknown-linux-gnu

cargo build --release -p lumenprix
rm -rf "$OUT/disc"
mkdir -p "$OUT/disc" "$OUT/store"
cargo run -q --release -p assets --target $HOST -- "$OUT/disc"
cp target/wasm32-unknown-unknown/release/lumenprix.wasm "$OUT/disc/GAME.WASM"
rm -f "$OUT/disc/map.png"
mv "$OUT/preview" "$OUT/disc-preview" 2>/dev/null || true
cat > "$OUT/disc/TANDEM.TOML" <<'TOML'
title = "Lumen Prix"
id = "lumenprix"
publisher = "Intella Studios"
year = 2003
version = "1.0"
entry = "GAME.WASM"
TOML
(cd "$ROOT" && cargo run -q --release -p tandem-sdk -- master "$OUT/disc" "$OUT/LumenPrix.iso" LUMENPRIX)
(cd "$ROOT" && cargo run -q --release -p tandem-sdk -- package "$OUT/disc" "$OUT/store")
echo "built $OUT"
