#!/bin/bash
# Install target/Flaude.app as /Applications/Flaude.app, the copy for daily use, so that
# rebuilding target/ during development never changes the app you are running.
# Refuses to replace a copy that is running; quit Flaude first.
set -euo pipefail

cd "$(dirname "$0")/.."
src="target/Flaude.app"
dest="/Applications/Flaude.app"

[ -d "$src" ] || { echo "install: $src not found; run 'make app' first" >&2; exit 1; }
if pgrep -f "^$dest/Contents/MacOS/flaude" >/dev/null; then
  echo "install: $dest is running; quit it (cmd+Q) and run 'make install' again" >&2
  exit 1
fi

tmp="/Applications/.Flaude.app.new"
rm -rf "$tmp"
cp -R "$src" "$tmp"
rm -rf "$dest"
mv "$tmp" "$dest"
codesign --verify --deep --strict "$dest"
echo "installed $dest"
echo "if agent hooks were installed from another copy, run: $dest/Contents/MacOS/flaude-ctl install-hooks claude"
