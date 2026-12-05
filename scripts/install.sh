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

case "$OS" in
  linux)
    URL="${BASE_URL}/rowlens-${VER}-linux-${ARCH}.tar.gz"
    echo "Downloading Rowlens from $URL..."
    curl -fsSL "$URL" -o "$TMP_DIR/rowlens.tar.gz"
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
