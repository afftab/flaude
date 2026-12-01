#!/bin/bash
# Run every scripts/ui-tests/*.ui through scripts/ui-test.sh (`make ui-test`).
#
# Scripts that need the key window or the screen (`# needs: active-window`, mouse tracking)
# or that ask for it (`# serial: on`) run one at a time; the rest run $FLAUDE_UI_JOBS at a
# time (default 4): each launch has its own throwaway HOME/state/run/config dirs and its own
# control socket, so launches do not interact, and the few scripts with a fixed /tmp marker
# use a name of their own. Output is printed per script, in name order, after the runs.
#
# Exit: 0 when nothing failed (skips are listed by name), 1 otherwise.
set -u

cd "$(dirname "$0")/.." || exit 1
JOBS="${FLAUDE_UI_JOBS:-4}"
OUT="$(mktemp -d "${TMPDIR:-/tmp}/uitall.XXXXXX")" || exit 1
trap 'rm -rf "$OUT"' EXIT

echo "== building debug app ==" >&2
cargo build >&2 || exit 1
export FLAUDE_UI_NO_BUILD=1

# One script; its log and exit code go to $OUT/<name>.{log,rc,secs}.
run_one() {
    local script="$1" name started rc
    name="$(basename "$script")"
    started=$(date +%s)
    ./scripts/ui-test.sh "$script" > "$OUT/$name.log" 2>&1
    rc=$?
    echo "$rc" > "$OUT/$name.rc"
    echo "$(( $(date +%s) - started ))" > "$OUT/$name.secs"
}
export -f run_one
export OUT

serial=()
parallel=()
for script in scripts/ui-tests/*.ui; do
    if grep -qE '^# (needs: active-window|serial: on)' "$script"; then
        serial+=("$script")
    else
        parallel+=("$script")
    fi
done

started=$(date +%s)
printf '%s\n' "${parallel[@]}" | xargs -P "$JOBS" -I{} bash -c 'run_one {}'
for script in "${serial[@]}"; do
    run_one "$script"
done
elapsed=$(( $(date +%s) - started ))

pass=0; fail=0; skip=0; skipped=""; failed=""
for script in scripts/ui-tests/*.ui; do
    name="$(basename "$script")"
    rc="$(cat "$OUT/$name.rc" 2>/dev/null || echo 99)"
    secs="$(cat "$OUT/$name.secs" 2>/dev/null || echo 0)"
    if [ "$rc" -eq 0 ]; then
        pass=$((pass + 1))
        echo "PASS  ${secs}s  $name"
    elif [ "$rc" -eq 77 ]; then
        skip=$((skip + 1)); skipped="$skipped $name"
        echo "SKIP  ${secs}s  $name"
    else
        fail=$((fail + 1)); failed="$failed $name"
        echo "FAIL  ${secs}s  $name (exit $rc); its log:"
        sed 's/^/      /' "$OUT/$name.log" | tail -40
    fi
done
echo "ui-tests: $pass passed, $fail failed, $skip skipped (${elapsed}s, $JOBS in parallel)"
if [ -n "$skipped" ]; then
    echo "ui-tests skipped (they need an active key window; run them by hand, see docs/manual-tests/ACTIVE-WINDOW.md):$skipped"
fi
if [ -n "$failed" ]; then
    echo "ui-tests FAILED:$failed"
fi
[ "$fail" -eq 0 ]
