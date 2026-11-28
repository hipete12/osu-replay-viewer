#!/usr/bin/env bash
# Builds dist/osu-replay-viewer-<version>-x86_64.AppImage
#
# Requirements: cargo, curl. appimagetool is downloaded to packaging/tools/ on first use.
set -euo pipefail
cd "$(dirname "$0")/.."

NAME=osu-replay-viewer
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
ARCH=x86_64
APPDIR=target/appimage/AppDir
TOOLS=packaging/tools
TOOL="$TOOLS/appimagetool-$ARCH.AppImage"
OUT="dist/$NAME-$VERSION-$ARCH.AppImage"

echo "==> Building release binary ($VERSION)"
cargo build --release --locked

echo "==> Assembling AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/256x256/apps" "$APPDIR/usr/share/doc/$NAME"
install -m755 "target/release/$NAME" "$APPDIR/usr/bin/$NAME"
install -m644 packaging/$NAME.desktop "$APPDIR/$NAME.desktop"
install -m644 packaging/$NAME.desktop "$APPDIR/usr/share/applications/$NAME.desktop"
install -m644 assets/icon.png "$APPDIR/$NAME.png"
install -m644 assets/icon.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/$NAME.png"
install -m644 assets/fonts/Inter-OFL.txt "$APPDIR/usr/share/doc/$NAME/Inter-OFL.txt"
install -m644 README.md "$APPDIR/usr/share/doc/$NAME/README.md"
ln -sf "$NAME.png" "$APPDIR/.DirIcon"
cat > "$APPDIR/AppRun" <<'APPRUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/osu-replay-viewer" "$@"
APPRUN
chmod +x "$APPDIR/AppRun"

if [ ! -x "$TOOL" ]; then
    echo "==> Downloading appimagetool"
    mkdir -p "$TOOLS"
    curl -fL --retry 3 -o "$TOOL" \
        "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$ARCH.AppImage"
    chmod +x "$TOOL"
    sha256sum "$TOOL"
fi

echo "==> Packing $OUT"
mkdir -p dist
# Extract-and-run avoids needing FUSE on the build machine.
ARCH=$ARCH APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --no-appstream "$APPDIR" "$OUT"
chmod +x "$OUT"
ls -lh "$OUT"
