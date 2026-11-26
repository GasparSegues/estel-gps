#!/usr/bin/env bash
# Genera Estel-GPS-<versió>-x86_64.AppImage portable.
#
# Compila contra glibc 2.28 amb cargo-zigbuild perquè el binari funcioni
# en distribucions antigues (Ubuntu 20.04+, Debian 10+, Fedora 29+...).
#
# Requisits: mise (rust + zig), cargo-zigbuild (`cargo install --locked cargo-zigbuild`).
# appimagetool es descarrega automàticament a ~/.cache/estel-gps-tools.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

TARGET=x86_64-unknown-linux-gnu
GLIBC=2.28
VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
TOOLS="$HOME/.cache/estel-gps-tools"
TARGET_DIR="$(mise exec -- cargo metadata --format-version 1 --no-deps \
  | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
OUT="${OUT:-$ROOT/dist}"

echo "==> Compilant estel-gps $VERSION (glibc $GLIBC)"
mise exec zig@0.13 -- sh -c "PATH=\$HOME/.cargo/bin:\$PATH cargo zigbuild --release --target $TARGET.$GLIBC"
BIN="$TARGET_DIR/$TARGET/release/estel-gps"

mkdir -p "$TOOLS"
if [ ! -x "$TOOLS/appimagetool" ]; then
  echo "==> Descarregant appimagetool"
  curl -sSL -o "$TOOLS/appimagetool" \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  chmod +x "$TOOLS/appimagetool"
fi

APPDIR="$(mktemp -d)/Estel-GPS.AppDir"
trap 'rm -rf "$(dirname "$APPDIR")"' EXIT
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/scalable/apps"

install -m755 "$BIN" "$APPDIR/usr/bin/estel-gps"
strip "$APPDIR/usr/bin/estel-gps" || true
install -m644 packaging/estel-gps.svg "$APPDIR/usr/share/icons/hicolor/scalable/apps/estel-gps.svg"
install -m644 packaging/estel-gps.desktop "$APPDIR/usr/share/applications/estel-gps.desktop"
mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
install -m644 packaging/estel-gps.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/estel-gps.png"
# A l'arrel cal un PNG: appimagetool en genera el .DirIcon
cp packaging/estel-gps.png "$APPDIR/estel-gps.png"
cp packaging/estel-gps.desktop "$APPDIR/estel-gps.desktop"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/estel-gps" "$@"
EOF
chmod +x "$APPDIR/AppRun"

mkdir -p "$OUT"
DEST="$OUT/Estel-GPS-$VERSION-x86_64.AppImage"
echo "==> Empaquetant $DEST"
ARCH=x86_64 "$TOOLS/appimagetool" --no-appstream "$APPDIR" "$DEST"
echo "==> Fet: $DEST"
