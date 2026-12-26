#!/usr/bin/env bash
# Install the Rowlens commands, templates and workflow into .specify/ and
# .claude/ again, after editing them here or after upgrading Spec Kit.
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v specify > /dev/null || { echo "specify is missing: uv tool install specify-cli" >&2; exit 1; }

if [ -d .specify/presets/rowlens-tdd ]; then specify preset remove rowlens-tdd; fi
specify preset add --dev scripts/speckit/rowlens-tdd --priority 5
if [ -d .specify/workflows/rowlens-feature ]; then specify workflow remove rowlens-feature; fi
specify workflow add scripts/speckit/rowlens-feature --dev

# Templates are written as finished overrides, not as part of the preset: Spec
# Kit's scripts need PyYAML to read a preset, and a plain python3 has none.
# Every core template gets one, since a missing override falls back to presets.
mkdir -p .specify/templates/overrides
for core in .specify/templates/*-template.md; do
  name=$(basename "$core" -template.md)
  out=".specify/templates/overrides/$name-template.md"
  if [ -f "scripts/speckit/templates/$name-template.md" ]; then
    cp "scripts/speckit/templates/$name-template.md" "$out"
  elif [ -f "scripts/speckit/templates/$name-addendum.md" ]; then
    { cat "$core"; echo; cat "scripts/speckit/templates/$name-addendum.md"; } > "$out"
  else
    cp "$core" "$out"
  fi
done
echo "Templates written to .specify/templates/overrides"
