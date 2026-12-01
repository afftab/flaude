#!/usr/bin/env bash
# Builds libghostty (GhosttyKit.xcframework + resources) at the pinned commit. See SPEC §4.1.
set -euo pipefail

GHOSTTY_REPO="https://github.com/supabitapp/ghostty.git"
GHOSTTY_SHA="c6b6c2c7cbca6d1408e6aee4cae54f2ee8c2511f"
ZIG_VERSION="0.16.0"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
src="${root}/vendor/ghostty"
out="${root}/vendor/.build/ghostty"
fingerprint_file="${out}/fingerprint"

# Locate zig: $ZIG, then Homebrew's versioned keg, then PATH.
zig="${ZIG:-}"
if [ -z "${zig}" ] && command -v brew >/dev/null 2>&1; then
  keg="$(brew --prefix zig@0.16 2>/dev/null || true)"
  [ -x "${keg}/bin/zig" ] && zig="${keg}/bin/zig"
fi
zig="${zig:-zig}"
if ! command -v "${zig}" >/dev/null 2>&1; then
  echo "error: zig not found. Install with: brew install zig@0.16" >&2; exit 1
fi
if [ "$("${zig}" version)" != "${ZIG_VERSION}" ]; then
  echo "error: need zig ${ZIG_VERSION}, found $("${zig}" version) at ${zig}" >&2; exit 1
fi

# Checkout pinned source.
if [ ! -d "${src}/.git" ]; then
  git init -q "${src}"
  git -C "${src}" remote add origin "${GHOSTTY_REPO}"
fi
if [ "$(git -C "${src}" rev-parse HEAD 2>/dev/null || true)" != "${GHOSTTY_SHA}" ]; then
  if [ "${FLAUDE_GHOSTTY_UNPINNED:-0}" != "1" ]; then
    git -C "${src}" fetch -q --depth 1 origin "${GHOSTTY_SHA}"
    git -C "${src}" checkout -q --detach FETCH_HEAD
  fi
fi

fingerprint="$( {
  git -C "${src}" rev-parse HEAD
  git -C "${src}" diff --no-ext-diff HEAD | shasum -a 256
  shasum -a 256 "${BASH_SOURCE[0]}"
  "${zig}" version
} | shasum -a 256 | awk '{print $1}')"

if [ -f "${fingerprint_file}" ] && [ "$(cat "${fingerprint_file}")" = "${fingerprint}" ] \
   && [ -d "${out}/GhosttyKit.xcframework" ] && [ -d "${out}/share/ghostty" ]; then
  echo "libghostty up to date (${out})"; exit 0
fi

mkdir -p "${out}"
cd "${src}"
rm -rf macos/GhosttyKit.xcframework
"${zig}" build \
  -Doptimize=ReleaseFast \
  -Demit-xcframework=true \
  -Demit-macos-app=false \
  -Dxcframework-target=native \
  -Dsentry=false \
  --prefix "${out}" \
  --cache-dir "${out}/.zig-cache" \
  --global-cache-dir "${out}/.zig-global-cache"

rsync -a --delete macos/GhosttyKit.xcframework/ "${out}/GhosttyKit.xcframework/"
rm -rf macos/GhosttyKit.xcframework
echo "${fingerprint}" > "${fingerprint_file}"
echo "built libghostty -> ${out}"
