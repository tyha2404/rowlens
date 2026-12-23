#!/usr/bin/env bash
# Generate Homebrew Cask, Scoop, and Winget manifests from dist/SHA256SUMS.
# Usage: scripts/generate-manifests.sh [version]
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
VERSION=${VERSION#v}
DIST=$ROOT/dist
SUMS=$DIST/SHA256SUMS

if [ ! -f "$SUMS" ]; then
  echo "Missing $SUMS (run packaging or generate SHA256SUMS first)" >&2
  exit 1
fi

lookup_sha() {
  local pattern=$1
  awk -v pat="$pattern" '$2 ~ pat { print $1; exit }' "$SUMS"
}

MACOS_DMG_SHA=$(lookup_sha "rowlens-${VERSION}-macos-universal\\.dmg$")
WIN_ZIP_SHA=$(lookup_sha "rowlens-${VERSION}-windows-x86_64\\.zip$")
WIN_SETUP_SHA=$(lookup_sha "rowlens-${VERSION}-windows-x86_64-setup\\.exe$")

OUT=$DIST/manifests
mkdir -p "$OUT/homebrew/Casks" "$OUT/scoop" "$OUT/winget"

if [ -n "$MACOS_DMG_SHA" ]; then
  sed -e "s/@VERSION@/$VERSION/g" \
      -e "s/@MACOS_DMG_SHA256@/$MACOS_DMG_SHA/g" \
      packaging/homebrew/rowlens.rb.tmpl > "$OUT/homebrew/Casks/rowlens.rb"
  echo "generated $OUT/homebrew/Casks/rowlens.rb"
else
  echo "skipping Homebrew Cask (macOS universal DMG checksum not found)"
fi

if [ -n "$WIN_ZIP_SHA" ]; then
  sed -e "s/@VERSION@/$VERSION/g" \
      -e "s/@WINDOWS_ZIP_SHA256@/$WIN_ZIP_SHA/g" \
      packaging/scoop/rowlens.json.tmpl > "$OUT/scoop/rowlens.json"
  echo "generated $OUT/scoop/rowlens.json"
else
  echo "skipping Scoop manifest (Windows zip checksum not found)"
fi

if [ -n "$WIN_SETUP_SHA" ]; then
  WIN_SETUP_SHA_UPPER=$(printf '%s' "$WIN_SETUP_SHA" | tr '[:lower:]' '[:upper:]')
  # winget-pkgs takes three files per version (version, installer, locale).
  for tmpl in packaging/winget/*.yaml.tmpl; do
    file=$OUT/winget/$(basename "$tmpl" .tmpl)
    sed -e "s/@VERSION@/$VERSION/g" \
        -e "s/@WINDOWS_SETUP_SHA256@/$WIN_SETUP_SHA_UPPER/g" \
        "$tmpl" > "$file"
    echo "generated $file"
  done
else
  echo "skipping Winget manifest (Windows setup.exe checksum not found)"
fi
