#!/usr/bin/env bash
# Assemble target/Flaude.app (SPEC §9.4): release binaries, Ghostty resources, icon, Info.plist,
# ad-hoc signature. Usage: scripts/bundle.sh   (run `make ghostty` first on a fresh checkout)
#
# The bundle is built in a staging directory and swapped into target/Flaude.app only after
# EVERY step (copy, plist, icon, signature, verification) succeeded, so a failure leaves the
# previous good bundle exactly as it was. The icon is committed (resources/AppIcon.icns), so
# this needs no PyObjC; `make icon` regenerates it.
#
# Environment (for the bundle self-test, scripts/test-bundle.sh):
#   FLAUDE_BUNDLE_ICON   icon file to use instead of resources/AppIcon.icns
#   FLAUDE_BUNDLE_OUT    bundle path to write instead of target/Flaude.app
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

ghostty_share="vendor/.build/ghostty/share"
if [[ ! -d "$ghostty_share/ghostty" || ! -d "$ghostty_share/terminfo" ]]; then
    echo "error: Ghostty resources missing in $ghostty_share; run 'make ghostty' first" >&2
    exit 1
fi

icon="${FLAUDE_BUNDLE_ICON:-resources/AppIcon.icns}"
if [[ ! -f "$icon" ]]; then
    echo "error: icon file $icon is missing (run 'make icon' to regenerate it)" >&2
    exit 1
fi

version="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/flaude/Cargo.toml | head -1)"
bundle_id="dev.flaude.app"
app="${FLAUDE_BUNDLE_OUT:-target/Flaude.app}"

# Keep this machine's paths out of the release binary (panic messages and debug info embed
# source paths): the repository, the cargo registry and the toolchain are remapped.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$root=/flaude --remap-path-prefix=$HOME/.cargo=/cargo --remap-path-prefix=$HOME/.rustup=/rustup"

echo "==> building release binaries"
cargo build --release -p flaude -p flaude-ctl

stage_root="$(mktemp -d "${TMPDIR:-/tmp}/flaude-bundle.XXXXXX")"
trap 'rm -rf "$stage_root"' EXIT
stage="$stage_root/Flaude.app"

echo "==> assembling (version $version)"
mkdir -p "$stage/Contents/MacOS" "$stage/Contents/Resources"
cp target/release/flaude target/release/flaude-ctl "$stage/Contents/MacOS/"
# Ghostty finds terminfo as a sibling of its resources dir, so both live in Resources/.
cp -R "$ghostty_share/ghostty" "$stage/Contents/Resources/ghostty"
cp -R "$ghostty_share/terminfo" "$stage/Contents/Resources/terminfo"
cp "$icon" "$stage/Contents/Resources/AppIcon.icns"

sed -e "s/@VERSION@/$version/g" -e "s/@BUNDLE_ID@/$bundle_id/g" \
    resources/Info.plist.tmpl > "$stage/Contents/Info.plist"
plutil -lint "$stage/Contents/Info.plist" > /dev/null

echo "==> ad-hoc signing"
codesign --force --deep -s - "$stage"
codesign --verify --deep --strict "$stage"

echo "==> checking the bundle"
scripts/check-bundle.sh "$stage"

# Everything worked: replace the old bundle only now.
mkdir -p "$(dirname "$app")"
old="$app.old.$$"
if [[ -e "$app" ]]; then
    mv "$app" "$old"
fi
mv "$stage" "$app"
rm -rf "$old"

echo "built $app"
