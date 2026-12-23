#!/usr/bin/env bash
# Build Linux release packages into dist/:
#   rowlens-<version>-linux-<arch>.tar.gz   (portable; run ./install.sh inside)
#   rowlens_<version>_<debarch>.deb          (when dpkg-deb is available)
#   SHA256SUMS
#
# Usage: scripts/package.sh [--no-build]
set -euo pipefail

if [ "$(uname -s)" = "Darwin" ]; then
  exec "$(dirname "$0")/package-macos.sh" "$@"
fi

cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(uname -m)
case "$ARCH" in
  x86_64) DEB_ARCH=amd64 ;;
  aarch64) DEB_ARCH=arm64 ;;
  *) DEB_ARCH=$ARCH ;;
esac
CARGO=${CARGO:-cargo}
[ -x "$HOME/.cargo/bin/cargo" ] && CARGO=${CARGO_OVERRIDE:-$HOME/.cargo/bin/cargo}

if [ "${1:-}" != "--no-build" ]; then
  "$CARGO" build --release -p rowlens-app
fi
BIN=$ROOT/target/release/rowlens
[ -x "$BIN" ] || { echo "missing $BIN (build first)" >&2; exit 1; }

DIST=$ROOT/dist
NAME=rowlens-$VERSION-linux-$ARCH
rm -rf "$DIST/$NAME" "$DIST/deb"
mkdir -p "$DIST"

# Install the app under a prefix-like tree: $1/bin, $1/share/...
stage() {
  local prefix=$1
  install -Dm755 "$BIN" "$prefix/bin/rowlens"
  install -Dm644 packaging/linux/rowlens.desktop "$prefix/share/applications/rowlens.desktop"
  install -Dm644 packaging/icons/rowlens.svg "$prefix/share/icons/hicolor/scalable/apps/rowlens.svg"
  local render=""
  if command -v rsvg-convert >/dev/null; then
    render="rsvg"
  elif command -v magick >/dev/null; then
    render="magick"
  fi
  for size in 32 48 64 128 256 512; do
    local out="$prefix/share/icons/hicolor/${size}x${size}/apps/rowlens.png"
    mkdir -p "$(dirname "$out")"
    case "$render" in
      rsvg) rsvg-convert -w "$size" -h "$size" packaging/icons/rowlens.svg -o "$out" ;;
      magick) magick -background none packaging/icons/rowlens.svg -resize "${size}x${size}" "$out" ;;
      *) rmdir -p --ignore-fail-on-non-empty "$(dirname "$out")"; break ;;
    esac
  done
  install -Dm644 README.md "$prefix/share/doc/rowlens/README.md"
  install -Dm644 LICENSE "$prefix/share/doc/rowlens/LICENSE"
  install -Dm644 THIRD_PARTY_LICENSES.txt "$prefix/share/doc/rowlens/THIRD_PARTY_LICENSES.txt"
  # Normal permissions whatever the umask (dirs 755, files 644).
  chmod -R u=rwX,go=rX "$prefix/share"
}

# ----- portable tarball --------------------------------------------------------
stage "$DIST/$NAME"
cat > "$DIST/$NAME/install.sh" <<'EOF'
#!/usr/bin/env sh
# Install Rowlens for the current user (or PREFIX=/usr/local sudo ./install.sh).
set -eu
PREFIX=${PREFIX:-$HOME/.local}
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$PREFIX"
cp -R "$HERE/bin" "$HERE/share" "$PREFIX/"
ESCAPED_PREFIX=$(printf '%s\n' "$PREFIX" | sed 's/[&|\\]/\\&/g')
sed -i.bak \
  -e "s|^Exec=rowlens$|Exec=$ESCAPED_PREFIX/bin/rowlens|" \
  -e "s|^Icon=rowlens$|Icon=$ESCAPED_PREFIX/share/icons/hicolor/scalable/apps/rowlens.svg|" \
  "$PREFIX/share/applications/rowlens.desktop"
rm -f "$PREFIX/share/applications/rowlens.desktop.bak"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -f -t "$PREFIX/share/icons/hicolor" || true
echo "Installed to $PREFIX (run: $PREFIX/bin/rowlens)"
case ":$PATH:" in *":$PREFIX/bin:"*) ;; *) echo "Note: $PREFIX/bin is not on your PATH." ;; esac
EOF
cat > "$DIST/$NAME/uninstall.sh" <<'EOF'
#!/usr/bin/env sh
# Remove what install.sh installed. Settings in ~/.config/rowlens are kept.
set -eu
PREFIX=${PREFIX:-$HOME/.local}
rm -f "$PREFIX/bin/rowlens" "$PREFIX/share/applications/rowlens.desktop"
rm -f "$PREFIX"/share/icons/hicolor/*/apps/rowlens.png "$PREFIX/share/icons/hicolor/scalable/apps/rowlens.svg"
rm -rf "$PREFIX/share/doc/rowlens"
echo "Removed Rowlens from $PREFIX"
EOF
chmod +x "$DIST/$NAME/install.sh" "$DIST/$NAME/uninstall.sh"
tar -C "$DIST" -czf "$DIST/$NAME.tar.gz" "$NAME"
echo "built $DIST/$NAME.tar.gz"

# ----- Debian package ------------------------------------------------------------
if command -v dpkg-deb >/dev/null; then
  PKG=$DIST/deb/rowlens_${VERSION}_${DEB_ARCH}
  stage "$PKG/usr"
  SIZE=$(du -sk "$PKG/usr" | cut -f1)
  mkdir -p "$PKG/DEBIAN"
  cat > "$PKG/DEBIAN/control" <<EOF
Package: rowlens
Version: $VERSION
Section: database
Priority: optional
Architecture: $DEB_ARCH
Installed-Size: $SIZE
Depends: libc6, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libfontconfig1, libfreetype6
Recommends: libvulkan1, libwayland-client0
Homepage: https://github.com/tyha2404/rowlens
Maintainer: Rowlens developers <noreply@invalid>
Description: Fast, native database IDE
 Rowlens queries and manages PostgreSQL, MySQL/MariaDB, SQL Server, SQLite,
 MongoDB and Redis databases: console tabs with per-tab sessions and transactions, a streaming result
 grid with export, metadata-aware completion, query history and SSH tunnels.
EOF
  dpkg-deb --root-owner-group --build "$PKG" "$DIST/rowlens_${VERSION}_${DEB_ARCH}.deb" >/dev/null
  rm -rf "$DIST/deb"
  echo "built $DIST/rowlens_${VERSION}_${DEB_ARCH}.deb"
fi

(cd "$DIST" && sha256sum ./*.tar.gz ./*.deb 2>/dev/null > SHA256SUMS)
echo "checksums in $DIST/SHA256SUMS"
