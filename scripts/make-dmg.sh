#!/bin/bash
# Package target/Flaude.app into target/Flaude.dmg (drag-to-Applications disk image).
# Uses only hdiutil. The app inside is ad-hoc signed, not notarized (see README, Install).
set -euo pipefail

cd "$(dirname "$0")/.."
app="target/Flaude.app"
dmg="target/Flaude.dmg"

[ -d "$app" ] || { echo "make-dmg: $app not found; run 'make app' first" >&2; exit 1; }

stage="$(mktemp -d "${TMPDIR:-/tmp}/flaude-dmg.XXXXXX")"
trap 'rm -rf "$stage"' EXIT

cp -R "$app" "$stage/Flaude.app"
ln -s /Applications "$stage/Applications"

rm -f "$dmg"
hdiutil create -quiet -volname "Flaude" -srcfolder "$stage" -format UDZO -fs HFS+ "$dmg"
hdiutil verify -quiet "$dmg"
echo "made $dmg ($(du -h "$dmg" | cut -f1))"
