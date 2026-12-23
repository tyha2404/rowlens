#!/usr/bin/env bash
# Build macOS release packages into dist/:
#   Rowlens.app
#   rowlens-<version>-macos-<arch>.zip
#   rowlens-<version>-macos-<arch>.dmg
#   SHA256SUMS
#
# Usage: scripts/package-macos.sh [--no-build] [--universal]
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
CARGO=${CARGO:-cargo}
[ -x "$HOME/.cargo/bin/cargo" ] && CARGO=${CARGO_OVERRIDE:-$HOME/.cargo/bin/cargo}

NO_BUILD=0
UNIVERSAL=0
for arg in "$@"; do
  case "$arg" in
    --no-build) NO_BUILD=1 ;;
    --universal) UNIVERSAL=1 ;;
    *) echo "Unknown option: $arg" >&2; exit 1 ;;
  esac
done

DIST=$ROOT/dist
APP_BUNDLE=$DIST/Rowlens.app
APP=$APP_BUNDLE/Contents
rm -rf "$APP_BUNDLE"
mkdir -p "$APP/MacOS" "$APP/Resources"

if [ "$UNIVERSAL" -eq 1 ]; then
  ARCH=universal
  if [ "$NO_BUILD" -eq 0 ]; then
    "$CARGO" build --release --target aarch64-apple-darwin -p rowlens-app
    "$CARGO" build --release --target x86_64-apple-darwin -p rowlens-app
  fi
  ARM_BIN=$ROOT/target/aarch64-apple-darwin/release/rowlens
  X64_BIN=$ROOT/target/x86_64-apple-darwin/release/rowlens
  [ -x "$ARM_BIN" ] || { echo "missing $ARM_BIN" >&2; exit 1; }
  [ -x "$X64_BIN" ] || { echo "missing $X64_BIN" >&2; exit 1; }
  lipo -create "$ARM_BIN" "$X64_BIN" -output "$APP/MacOS/rowlens"
  # Two full release builds (one per architecture) fill a hosted runner's disk,
  # and `hdiutil create` below then fails with "No space left on device". The
  # universal binary is already in the app bundle, so nothing under target/ is
  # needed any more. Only do this on CI so local incremental builds keep theirs.
  if [ -n "${CI:-}" ]; then
    echo "Disk before cleanup:"; df -h / "$ROOT" || true
    rm -rf "$ROOT/target"
    echo "Disk after cleanup:"; df -h / "$ROOT" || true
  fi
else
  HOST_ARCH=$(uname -m)
  case "$HOST_ARCH" in
    arm64|aarch64) ARCH=arm64 ;;
    x86_64) ARCH=x86_64 ;;
    *) ARCH=$HOST_ARCH ;;
  esac
  if [ "$NO_BUILD" -eq 0 ]; then
    "$CARGO" build --release -p rowlens-app
  fi
  BIN=$ROOT/target/release/rowlens
  [ -x "$BIN" ] || { echo "missing $BIN (build first)" >&2; exit 1; }
  cp "$BIN" "$APP/MacOS/rowlens"
fi

chmod +x "$APP/MacOS/rowlens"
sed "s/@VERSION@/$VERSION/g" packaging/macos/Info.plist > "$APP/Info.plist"

# Generate Rowlens.icns from packaging/icons/rowlens.svg if a renderer + iconutil exist.
if command -v iconutil >/dev/null; then
  ICONSET=$(mktemp -d)/Rowlens.iconset
  mkdir -p "$ICONSET"
  render_png() {
    local size=$1 out=$2
    if command -v rsvg-convert >/dev/null; then
      rsvg-convert -w "$size" -h "$size" packaging/icons/rowlens.svg -o "$out"
    elif command -v magick >/dev/null; then
      magick -background none packaging/icons/rowlens.svg -resize "${size}x${size}" "$out"
    else
      return 1
    fi
  }
  if render_png 1024 "$ICONSET/icon_512x512@2x.png"; then
    for pair in "16 16x16" "32 16x16@2x" "32 32x32" "64 32x32@2x" "128 128x128" "256 128x128@2x" "256 256x256" "512 256x256@2x" "512 512x512"; do
      set -- $pair
      sips -z "$1" "$1" "$ICONSET/icon_512x512@2x.png" --out "$ICONSET/icon_${2}.png" >/dev/null
    done
    iconutil -c icns "$ICONSET" -o "$APP/Resources/Rowlens.icns"
  fi
  rm -rf "$(dirname "$ICONSET")"
fi

# Before signing: the signature covers everything in the bundle.
cp LICENSE THIRD_PARTY_LICENSES.txt "$APP/Resources/"

# Optional code signing when APPLE_SIGNING_IDENTITY is provided.
if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
  echo "Signing Rowlens.app with identity: $APPLE_SIGNING_IDENTITY"
  codesign --force --deep --options runtime --timestamp \
    --sign "$APPLE_SIGNING_IDENTITY" "$APP_BUNDLE"
  codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"
fi

ZIP_NAME="rowlens-$VERSION-macos-$ARCH.zip"
(cd "$DIST" && ditto -c -k --keepParent Rowlens.app "$ZIP_NAME")
echo "built $DIST/$ZIP_NAME"

# Optional notarization when App Store Connect API credentials are provided.
NOTARIZED=0
if [ -n "${APPLE_SIGNING_IDENTITY:-}" ] \
  && [ -n "${APPLE_NOTARY_KEY_PATH:-}" ] \
  && [ -n "${APPLE_NOTARY_KEY_ID:-}" ] \
  && [ -n "${APPLE_NOTARY_ISSUER_ID:-}" ]; then
  echo "Notarizing Rowlens.app..."
  xcrun notarytool submit "$DIST/$ZIP_NAME" \
    --key "$APPLE_NOTARY_KEY_PATH" \
    --key-id "$APPLE_NOTARY_KEY_ID" \
    --issuer "$APPLE_NOTARY_ISSUER_ID" \
    --wait
  xcrun stapler staple "$APP_BUNDLE"
  # Re-zip so the distributed archive includes the stapled ticket.
  rm -f "$DIST/$ZIP_NAME"
  (cd "$DIST" && ditto -c -k --keepParent Rowlens.app "$ZIP_NAME")
  NOTARIZED=1
fi

if command -v hdiutil >/dev/null; then
  DMG_NAME="rowlens-$VERSION-macos-$ARCH.dmg"
  [ -n "${CI:-}" ] && { echo "Disk before creating the DMG:"; df -h / "${TMPDIR:-/tmp}" || true; }
  DMG_STAGE=$(mktemp -d)
  cp -R "$APP_BUNDLE" "$DMG_STAGE/"
  ln -s /Applications "$DMG_STAGE/Applications"
  # "No space left on device" from hdiutil usually refers to the image, not the
  # host disk: with -srcfolder alone hdiutil estimates the volume size from the
  # source, and that estimate can be too small for the large universal binary.
  # Size the volume explicitly from the staged contents plus headroom (the
  # compressed UDZO output stays small regardless).
  DMG_SIZE_MB=$(( $(du -sm "$DMG_STAGE" | cut -f1) * 13 / 10 + 50 ))
  # hdiutil on hosted runners also fails intermittently ("Resource busy"), so
  # retry a few times before giving up.
  DMG_OK=0
  for attempt in 1 2 3; do
    if hdiutil create -volname "Rowlens" -srcfolder "$DMG_STAGE" -fs HFS+ \
        -size "${DMG_SIZE_MB}m" -ov -format UDZO "$DIST/$DMG_NAME" >/dev/null; then
      DMG_OK=1; break
    fi
    echo "hdiutil create failed (attempt $attempt, size ${DMG_SIZE_MB}m); retrying..." >&2
    sleep 5
  done
  rm -rf "$DMG_STAGE"
  [ "$DMG_OK" -eq 1 ] || { echo "could not create $DMG_NAME" >&2; exit 1; }
  if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
    codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DIST/$DMG_NAME"
  fi
  if [ "$NOTARIZED" -eq 1 ]; then
    echo "Notarizing $DMG_NAME..."
    xcrun notarytool submit "$DIST/$DMG_NAME" \
      --key "$APPLE_NOTARY_KEY_PATH" \
      --key-id "$APPLE_NOTARY_KEY_ID" \
      --issuer "$APPLE_NOTARY_ISSUER_ID" \
      --wait
    xcrun stapler staple "$DIST/$DMG_NAME"
  fi
  echo "built $DIST/$DMG_NAME"
fi

if command -v shasum >/dev/null; then
  (cd "$DIST" && shasum -a 256 ./*.zip ./*.dmg 2>/dev/null > SHA256SUMS)
  echo "checksums in $DIST/SHA256SUMS"
fi
