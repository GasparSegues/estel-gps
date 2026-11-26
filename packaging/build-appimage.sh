#!/usr/bin/env bash
# Genera Estel-GPS-<versió>-x86_64.AppImage portable.
#
# Compila contra glibc 2.28 amb cargo-zigbuild perquè el binari funcioni
# en distribucions antigues (Ubuntu 20.04+, Debian 10+, Fedora 29+...).
#
# Requisits: mise (rust + zig), cargo-zigbuild (`cargo install --locked cargo-zigbuild`).
# appimagetool es descarrega automàticament a ~/.cache/estel-gps-tools.
#
# La versió surt de Cargo.toml i de l'estat de git (vegeu packaging/version.sh):
#   packaging/build-appimage.sh            versió de desenvolupament si hi ha canvis (0.2.0+g1a2b3c4.dirty)
#   packaging/build-appimage.sh --release  falla si el codi no està net o la versió ja està publicada
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

TARGET=x86_64-unknown-linux-gnu
GLIBC=2.28
VERSION="$(packaging/version.sh "$@")"
TOOLS="$HOME/.cache/estel-gps-tools"
TARGET_DIR="$(mise exec -- cargo metadata --format-version 1 --no-deps \
  | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
OUT="${OUT:-$ROOT/dist}"

echo "==> Compilant estel-gps $VERSION (glibc $GLIBC)"
# ESTEL_VERSION queda dins del binari: l'aplicació la mostra a la barra superior i amb --version
ESTEL_VERSION="$VERSION" mise exec zig@0.13 -- sh -c "PATH=\$HOME/.cargo/bin:\$PATH cargo zigbuild --release --target $TARGET.$GLIBC"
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
mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
install -m644 packaging/estel-gps.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/estel-gps.png"
# A l'arrel cal un PNG: appimagetool en genera el .DirIcon
cp packaging/estel-gps.png "$APPDIR/estel-gps.png"
# versió al llançador (X-AppImage-Version), també a la còpia de usr/share/applications
for d in "$APPDIR/estel-gps.desktop" "$APPDIR/usr/share/applications/estel-gps.desktop"; do
  { cat packaging/estel-gps.desktop; echo "X-AppImage-Version=$VERSION"; } > "$d"
done

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/estel-gps" "$@"
EOF
chmod +x "$APPDIR/AppRun"

mkdir -p "$OUT"
DEST="$OUT/Estel-GPS-$VERSION-x86_64.AppImage"
echo "==> Empaquetant $DEST"
ARCH=x86_64 VERSION="$VERSION" "$TOOLS/appimagetool" --no-appstream "$APPDIR" "$DEST"
echo "==> Fet: $DEST"
