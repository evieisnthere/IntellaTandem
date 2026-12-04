#!/bin/bash
# Builds Lumen Prix: the game, its disc folder, a burnable ISO and a store
# package.
#
#   games/build-lumenprix.sh [OUT_DIR]     (default: dist/lumenprix)
#
# Output:
#   OUT/disc/                    the disc's files (usable directly with --bay-a)
#   OUT/LumenPrix.iso            ISO 9660 image to burn to a CD-R/RW
#   store/lumenprix/             the store's copy: package, entry.toml, icon.png
#                                (in the repository's own store/, which the
#                                console reads; set STORE to put it elsewhere)
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(cd .. && pwd)
OUT=$(realpath -m "${1:-$ROOT/dist/lumenprix}")
HOST=x86_64-unknown-linux-gnu

cargo build --release -p lumenprix
rm -rf "$OUT/disc"
rm -rf "$OUT/store"
mkdir -p "$OUT/disc"
cargo run -q --release -p assets --target $HOST -- "$OUT/disc"
cp target/wasm32-unknown-unknown/release/lumenprix.wasm "$OUT/disc/GAME.WASM"
rm -f "$OUT/disc/map.png"
mv "$OUT/preview" "$OUT/disc-preview" 2>/dev/null || true
cat > "$OUT/disc/TANDEM.TOML" <<'TOML'
title = "Lumen Prix"
id = "lumenprix"
publisher = "Intella Studios"
year = 2003
version = "1.1"
entry = "GAME.WASM"
flag = "both"
genre = "Racing"
blurb = "Three laps of the Harbour Loop against five league pilots, at 500 km/h."
art = "ART/ICON.PNG"
TOML
(cd "$ROOT" && cargo run -q --release -p tandem-sdk -- master "$OUT/disc" "$OUT/LumenPrix.iso" LUMENPRIX)
STORE=$(realpath -m "${STORE:-$ROOT/store}")
rm -f "$STORE"/lumenprix/*.tpkg
(cd "$ROOT" && cargo run -q --release -p tandem-sdk -- package "$OUT/disc" "$STORE")
(cd "$ROOT" && cargo run -q --release -p tandem-sdk -- index "$STORE")
echo "built $OUT"
