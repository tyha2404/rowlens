#!/usr/bin/env sh
set -eu

REPO="${ROWLENS_REPO:-tyha2404/rowlens}"
VERSION="${ROWLENS_VERSION:-latest}"
PREFIX="${ROWLENS_PREFIX:-$HOME/.local}"

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCH="x86_64" ;;
  aarch64|arm64) ARCH="aarch64" ;;
  *) echo "Unsupported architecture: $ARCH" >&2; exit 1 ;;
esac

if [ "$VERSION" = "latest" ]; then
  TAG="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest" 2>/dev/null | sed 's#.*/##' || true)"
  case "$TAG" in
    v*) VERSION="$TAG" ;;
    *)
      echo "rowlens: no release published yet at https://github.com/$REPO/releases." >&2
      echo "Build from source instead: cargo install --git https://github.com/$REPO rowlens-app" >&2
      exit 1
      ;;
  esac
fi
VER="${VERSION#v}"
BASE_URL="https://github.com/$REPO/releases/download/v${VER}"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

# verify <file> <asset name>: the download must match the release's SHA256SUMS.
verify() {
  curl -fsSL "$BASE_URL/SHA256SUMS" -o "$TMP_DIR/SHA256SUMS" || {
    echo "rowlens: could not download SHA256SUMS; nothing was installed." >&2
    exit 1
  }
  EXPECTED="$(awk -v name="$2" '{ sub(/^[*]?([.]\/)?/, "", $2) } $2 == name { print $1; exit }' "$TMP_DIR/SHA256SUMS")"
  if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL="$(sha256sum "$1" | cut -d' ' -f1)"
  else
    ACTUAL="$(shasum -a 256 "$1" | cut -d' ' -f1)"
  fi
  if [ -z "$EXPECTED" ] || [ "$EXPECTED" != "$ACTUAL" ]; then
    echo "rowlens: checksum of $2 does not match SHA256SUMS; nothing was installed." >&2
    exit 1
  fi
}

case "$OS" in
  linux)
    if [ "$ARCH" != "x86_64" ]; then
      echo "rowlens: there is no prebuilt Linux package for $ARCH yet." >&2
      echo "Build from source instead: cargo install --git https://github.com/$REPO rowlens-app" >&2
      exit 1
    fi
    URL="${BASE_URL}/rowlens-${VER}-linux-${ARCH}.tar.gz"
    echo "Downloading Rowlens from $URL..."
    curl -fsSL "$URL" -o "$TMP_DIR/rowlens.tar.gz"
    verify "$TMP_DIR/rowlens.tar.gz" "${URL##*/}"
    tar -xzf "$TMP_DIR/rowlens.tar.gz" -C "$TMP_DIR"
    PREFIX="$PREFIX" sh "$TMP_DIR"/rowlens-*/install.sh
    ;;
  darwin)
    MAC_ARCH="$ARCH"
    [ "$MAC_ARCH" = "aarch64" ] && MAC_ARCH="arm64"
    URL="${BASE_URL}/rowlens-${VER}-macos-universal.zip"
    if ! curl -fsSL "$URL" -o "$TMP_DIR/rowlens.zip" 2>/dev/null; then
      URL="${BASE_URL}/rowlens-${VER}-macos-${MAC_ARCH}.zip"
      echo "Downloading Rowlens from $URL..."
      curl -fsSL "$URL" -o "$TMP_DIR/rowlens.zip"
    else
      echo "Downloaded Rowlens from $URL"
    fi
    verify "$TMP_DIR/rowlens.zip" "${URL##*/}"
    ditto -x -k "$TMP_DIR/rowlens.zip" "$TMP_DIR/app"
    if [ -n "${ROWLENS_APP_DIR:-}" ]; then
      APP_DIR="$ROWLENS_APP_DIR"
    elif [ -w /Applications ]; then
      APP_DIR="/Applications"
    else
      APP_DIR="$HOME/Applications"
    fi
    mkdir -p "$APP_DIR"
    rm -rf "$APP_DIR/Rowlens.app"
    mv "$TMP_DIR/app/Rowlens.app" "$APP_DIR/Rowlens.app"
    xattr -cr "$APP_DIR/Rowlens.app" 2>/dev/null || true
    echo "Installed Rowlens.app to $APP_DIR/Rowlens.app"
    ;;
  *)
    echo "Unsupported OS: $OS" >&2
    exit 1
    ;;
esac
