#!/bin/bash
# Build the Intella Tandem AppImage.
#
#   packaging/build-appimage.sh
#
# Needs: Rust (cargo), libasound2-dev, libudev-dev, and appimagetool on PATH
# (or APPIMAGETOOL=/path/to/appimagetool-x86_64.AppImage).
# Output: dist/Intella_Tandem-x86_64.AppImage

set -euo pipefail
cd "$(dirname "$0")/.."

APPIMAGETOOL="${APPIMAGETOOL:-appimagetool}"
APPDIR=dist/AppDir
OUT=dist/Intella_Tandem-x86_64.AppImage

cargo build --release -p intella-tandem

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib" "$APPDIR/usr/share/icons/hicolor/256x256/apps"
cp target/release/intella-tandem "$APPDIR/usr/bin/"
strip "$APPDIR/usr/bin/intella-tandem" || true

# Libraries loaded at runtime by name that some desktops lack. GPU drivers,
# the Vulkan loader, ALSA and udev always come from the host system.
for lib in libxkbcommon-x11.so.0 libxkbcommon.so.0 libxcb-xkb.so.1; do
    path=$(ldconfig -p | awk -v l="$lib" '$1 == l && /x86-64/ {print $NF; exit}')
    if [ -n "$path" ]; then
        cp -L "$path" "$APPDIR/usr/lib/"
    else
        echo "warning: $lib not found; not bundled" >&2
    fi
done

# The shelf of discs for the virtual tray (quick menu, Bay A): the games'
# ISOs and the sampler audio CD, built by games/build-*.sh and
# `assets sampler` if they're there.
SHELF="$APPDIR/usr/share/intella-tandem/shelf"
mkdir -p "$SHELF"
for iso in dist/pip/Pip.iso dist/rollout/Rollout.iso dist/lumenprix/LumenPrix.iso; do
    if [ -f "$iso" ]; then cp "$iso" "$SHELF/"; else echo "warning: $iso not built; not on the shelf" >&2; fi
done
if [ -d dist/shelf ]; then cp -r dist/shelf/. "$SHELF/"; fi

cp packaging/intella-tandem.png "$APPDIR/intella-tandem.png"
cp packaging/intella-tandem.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/"
cp packaging/intella-tandem.desktop "$APPDIR/"
cp packaging/AppRun "$APPDIR/AppRun"
chmod +x "$APPDIR/AppRun"

ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --no-appstream "$APPDIR" "$OUT"
echo "built $OUT"
