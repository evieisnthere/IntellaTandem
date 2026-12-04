#!/bin/bash
# Builds PIP: Inside the Tandem: the game, its disc folder, a burnable ISO
# and a store package.
#
#   games/build-pip.sh [OUT_DIR]     (default: dist/pip)
#
# Output:
#   OUT/disc/          the disc's files (usable directly with --bay-a)
#   OUT/Pip.iso        ISO 9660 image to burn to a CD-R/RW
#   store/pip/         the store's copy (set STORE to put it elsewhere)
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(cd .. && pwd)
OUT=$(realpath -m "${1:-$ROOT/dist/pip}")
HOST=x86_64-unknown-linux-gnu

cargo build --release -p pip
rm -rf "$OUT/disc"
mkdir -p "$OUT/disc"
cargo run -q --release -p assets --target $HOST -- pip "$OUT/disc"
cp target/wasm32-unknown-unknown/release/pip.wasm "$OUT/disc/GAME.WASM"
cat > "$OUT/disc/TANDEM.TOML" <<'TOML'
title = "PIP: Inside the Tandem"
id = "pip"
publisher = "Intella Studios"
year = 2003
version = "1.0"
entry = "GAME.WASM"
flag = "both"
genre = "Platformer"
blurb = "Roll a chrome marble through the console's own insides: the clock, the disc drive, the Lumen GPU and the pad port."
art = "ART/ICON.PNG"
TOML
(cd "$ROOT" && cargo run -q --release -p tandem-sdk -- master "$OUT/disc" "$OUT/Pip.iso" PIP)
if [ -z "${NO_STORE:-}" ]; then
  STORE=$(realpath -m "${STORE:-$ROOT/store}")
  rm -f "$STORE"/pip/*.tpkg
  (cd "$ROOT" && cargo run -q --release -p tandem-sdk -- package "$OUT/disc" "$STORE")
  (cd "$ROOT" && cargo run -q --release -p tandem-sdk -- index "$STORE")
fi
echo "built $OUT"
