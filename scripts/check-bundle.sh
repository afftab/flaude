#!/usr/bin/env bash
# Static checks of an assembled Flaude.app (SPEC §9.4); run by scripts/bundle.sh before the
# bundle is put in place, and usable by hand: scripts/check-bundle.sh target/Flaude.app
#
# NEVER launches the bundle: a release build compiles out FLAUDE_NO_ACTIVATE and would take
# keyboard focus. Everything here is read-only inspection (plutil, codesign, lipo, otool,
# strings, vtool).
set -uo pipefail

app="${1:?usage: check-bundle.sh <Flaude.app>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
fail=0
problem() {
    echo "check-bundle: FAIL: $*" >&2
    fail=1
}

plist="$app/Contents/Info.plist"
[[ -f "$plist" ]] || problem "no Info.plist"
plutil -lint "$plist" > /dev/null 2>&1 || problem "Info.plist is not valid"

# Every privacy usage description in resources/usage-description-keys.txt must be present.
while IFS= read -r key; do
    [[ -z "$key" ]] && continue
    /usr/libexec/PlistBuddy -c "Print :$key" "$plist" > /dev/null 2>&1 \
        || problem "Info.plist lacks $key (macOS would deny that permission silently)"
done < "$root/resources/usage-description-keys.txt"

for exe in flaude flaude-ctl; do
    bin="$app/Contents/MacOS/$exe"
    [[ -x "$bin" ]] || { problem "missing executable $exe"; continue; }
    lipo -info "$bin" 2>/dev/null | grep -q "arm64" || problem "$exe is not an arm64 binary"
    # Only system libraries: anything else would have to travel in the bundle.
    outside="$(otool -L "$bin" | tail -n +2 | awk '{print $1}' \
        | grep -v '^/usr/lib/\|^/System/Library/\|^@rpath/' || true)"
    [[ -z "$outside" ]] || problem "$exe links libraries outside the system: $outside"
    # No machine-specific paths in the shipped binaries.
    leaked="$(strings -a "$bin" | grep -c "/Users/" || true)"
    [[ "$leaked" -eq 0 ]] || problem "$exe embeds $leaked '/Users/...' path string(s) (see --remap-path-prefix in bundle.sh)"
done

[[ -d "$app/Contents/Resources/ghostty" ]] || problem "Ghostty resources missing"
[[ -d "$app/Contents/Resources/terminfo" ]] || problem "terminfo missing"
[[ -f "$app/Contents/Resources/AppIcon.icns" ]] || problem "icon missing"

codesign --verify --deep --strict "$app" 2> /dev/null || problem "code signature does not verify"

if [[ "$fail" -eq 0 ]]; then
    echo "check-bundle: ok ($(du -sh "$app" | awk '{print $1}'))"
fi
exit "$fail"
