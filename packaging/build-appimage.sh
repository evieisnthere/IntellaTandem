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

cp packaging/intella-tandem.png "$APPDIR/intella-tandem.png"
cp packaging/intella-tandem.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/"
cp packaging/intella-tandem.desktop "$APPDIR/"
cp packaging/AppRun "$APPDIR/AppRun"
chmod +x "$APPDIR/AppRun"

ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --no-appstream "$APPDIR" "$OUT"
echo "built $OUT"
