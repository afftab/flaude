#!/usr/bin/env bash
# Self-test of scripts/bundle.sh: a build that fails part-way must leave the PREVIOUS bundle
# exactly as it was (it used to delete the old bundle first, then fail at the icon step and
# leave an unsigned, icon-less app in its place). Never launches the app.
#
# Usage: scripts/test-bundle.sh      (takes a few seconds once the release build is cached)
set -uo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

work="$(mktemp -d "${TMPDIR:-/tmp}/flaude-bundle-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

out="$work/Flaude.app"
# A stand-in "previous good bundle" with a recognisable file.
mkdir -p "$out/Contents"
echo "previous bundle" > "$out/Contents/marker"

if FLAUDE_BUNDLE_OUT="$out" FLAUDE_BUNDLE_ICON="$work/no-such-icon.icns" scripts/bundle.sh > "$work/log" 2>&1; then
    echo "test-bundle: FAIL: bundle.sh succeeded although its icon is missing" >&2
    exit 1
fi
if [[ "$(cat "$out/Contents/marker" 2> /dev/null)" != "previous bundle" ]]; then
    echo "test-bundle: FAIL: a failed build disturbed the previous bundle" >&2
    tail -5 "$work/log" >&2
    exit 1
fi
leftovers="$(ls -d "$work"/Flaude.app.old.* 2> /dev/null || true)"
if [[ -n "$leftovers" ]]; then
    echo "test-bundle: FAIL: a failed build left $leftovers behind" >&2
    exit 1
fi
echo "test-bundle: ok (a failed build leaves the previous bundle untouched)"
