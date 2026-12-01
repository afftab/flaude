#!/bin/bash
# Leak check for the Flaude debug build (SPEC §11.2b; documented in CLAUDE.md).
#
# Drives one debug app instance through the in-process input driver:
#   (a) two rounds of 40 tab open/close cycles,
#   (b) 40 Settings-window open/close cycles,
#   (c) 40 rename start/commit cycles,
#   (d) 200 `flaude-ctl hook` events at one tab,
#   (e) 60 s idle with CPU samples and one `leaks` pass.
# At every phase boundary the sampler settles, then takes THREE readings of
# rss/fds/threads spaced 1 s apart; the gate (scripts/leak-gate.py, stdlib only)
# judges the MEDIAN of each triple over the whole run:
#   - final idle vs post-round-1 baseline: fds +12 / threads +6 allowed,
#   - fds or threads rising at EVERY boundary fails (noise comes back down),
#   - final idle rss under 1.5x the post-round-1 rss,
#   - only REAL `leaks` entries (raw Leak: / ROOT LEAK: blocks, Objective-C
#     `ROOT LEAK: <Class 0x..>` objects and `ROOT CYCLE:` reference cycles) that
#     mention flaude fail; header lines never count; a `leaks` run with no summary
#     fails. The first cycle of every drive phase asserts its effect (tab count, Settings
#     window, rename field) so a dead driver cannot pass. The app is launched with
#     MallocStackLogging=1 so entries carry flaude frames at all.
# The gate self-test (fabricated series + fabricated leaks output, including real
# Objective-C leak and cycle formats) runs in `make check` (`make gates`):
#   python3 -I scripts/leak-gate.py --self-test
#
# Debug-only: needs target/debug/flaude + target/debug/flaude-ctl (built on demand).
# Never activates the app (FLAUDE_NO_ACTIVATE=1); throwaway HOME/state/run/config dirs
# under a short temp path, removed on exit; the app is killed explicitly at the end.
#
# Usage: scripts/leak-check.sh          (about 4-5 minutes; the full run, for releases)
#        LEAK_QUICK=1 scripts/leak-check.sh   (about 3 minutes, for day-to-day work)
# Exit:  0 = pass, 1 = growth / Flaude leak / driver failure, 77 = the driver could
#        not get a key window in this environment (rerun when the Mac is idle).

set -u

cd "$(dirname "$0")/.." || exit 1
BIN=target/debug/flaude
CTL=target/debug/flaude-ctl

if [ ! -x "$BIN" ] || [ ! -x "$CTL" ]; then
  echo "leak-check: building debug binaries (first run can take a while)" >&2
  cargo build -q -p flaude -p flaude-ctl || exit 1
fi

if [ "${LEAK_QUICK:-0}" = "1" ]; then
  # Quick mode (about 3 minutes) for day-to-day work: fewer cycles, a shorter idle. The
  # gate and its limits are the same, but fewer cycles show only bigger leaks; the release
  # check uses the full run below.
  CYCLES_A=15; CYCLES_B=15; CYCLES_C=15; CYCLES_D=80
  IDLE_STEP=8
else
  CYCLES_A=40    # tab open/close per round, two rounds
  CYCLES_B=40    # Settings open/close
  CYCLES_C=40    # rename start/commit
  CYCLES_D=200   # hook events
  IDLE_STEP=20   # seconds between the three idle CPU samples
fi
HOOK_DELAY=0.025
TAIL=12        # seconds between phase end and the next phase (the sampler's window)
SETTLE=3       # settle before every sampling burst (allocation churn calms down)

# --- emit the driver script; the same numbers schedule the sampler -----------------
TMP=$(mktemp -d "${TMPDIR:-/tmp}/flaude-leak.XXXXXXXX") || exit 1
SAMPLES="$TMP/samples.jsonl"
SCRIPT="$TMP/leak-drive.ui"
# Per-cycle time, driver gaps included: the driver adds a 60 ms gap after every command
# that is not a `wait`, so a tab cycle costs 2*(60+120) = 360 ms, a Settings cycle
# 2*(60+180) = 480 ms and a rename cycle 3*60+2*120 = 420 ms; the numbers below carry a
# margin for the real cost of creating tabs and windows, so a sampling burst never
# lands in the next phase's churn.
A_MS=$((CYCLES_A * 420))
B_MS=$((CYCLES_B * 540))
C_MS=$((CYCLES_C * 480))
{
  echo "wait 2500"
  # The first cycle of each phase ASSERTS its effect, so a command that silently stopped
  # working (a renamed shortcut, a driver that did not start) fails the run instead of
  # leaving an idle app that trivially "does not leak".
  for round in 1 2; do
    for cycle in $(seq 1 "$CYCLES_A"); do
      echo "key cmd+t"; echo "wait 120"
      [ "$cycle" -eq 1 ] && echo "expect-tabs 2"
      echo "key cmd+w"; echo "wait 120"
      [ "$cycle" -eq 1 ] && echo "expect-tabs 1"
    done
    echo "wait $((TAIL * 1000))"
  done
  for cycle in $(seq 1 "$CYCLES_B"); do
    echo "key cmd+,"; echo "wait 180"
    [ "$cycle" -eq 1 ] && echo "expect-window Settings shown"
    echo "key escape"; echo "wait 180"
    [ "$cycle" -eq 1 ] && echo "expect-window Settings hidden"
  done
  echo "wait $((TAIL * 1000))"
  for cycle in $(seq 1 "$CYCLES_C"); do
    echo "key cmd+shift+r"; echo "wait 120"
    [ "$cycle" -eq 1 ] && echo "expect-focus field"
    echo "type r"; echo "key return"
    echo "wait 120"
    [ "$cycle" -eq 1 ] && echo "expect-focus terminal"
  done
  echo "wait $((TAIL * 1000))"
  # idle tail; FLAUDE_DEBUG_QUIT_AFTER ends the app in the middle of it
  # (180 s so the final burst + the leaks pass finish before the driver does)
  echo "wait 180000"
} > "$SCRIPT"

# Sampler schedule, seconds after the control socket appeared (S0): mid-tail of each phase.
# S_START anchors sleep_until; sampling bursts take ~9 s and the schedule keeps a
# >= 12 s window, so absolute scheduling absorbs the burst duration.
S_T0=6
S_T1=$((S_T0 + A_MS / 1000 + 6))
S_T2=$((S_T1 + TAIL + A_MS / 1000 + 6))
S_T3=$((S_T2 + TAIL + B_MS / 1000 + 6))
S_T4=$((S_T3 + TAIL + C_MS / 1000 + 6))
HOOK_SECONDS=$((CYCLES_D * 25 / 1000 + 2))
S_T5=$((S_T4 + HOOK_SECONDS + 12))
QUIT_AFTER=$((S_T5 + 3 * IDLE_STEP + 70))

# --- throwaway environment ---------------------------------------------------------
export HOME="$TMP/home"
STATE="$TMP/state"; RUN="$TMP/run"; CONF="$TMP/conf"
mkdir -p "$HOME" "$STATE" "$RUN" "$CONF"
cat > "$CONF/config.toml" <<CFG
[general]
default_cwd = "/tmp"
confirm_close_busy = false
restore_tabs = false
CFG

# A run started from inside a Flaude tab inherits that tab's FLAUDE_* variables (socket,
# ctl, tab id, state dirs). Clear them so a test app can never reach the user's own app.
unset FLAUDE_SOCKET FLAUDE_CTL FLAUDE_TAB_ID FLAUDE_CONFIG FLAUDE_STATE_DIR FLAUDE_RUN_DIR \
    FLAUDE_JOBS_DIR FLAUDE_DEBUG_TABS FLAUDE_NO_ACTIVATE FLAUDE_DEBUG_NO_OPEN

export FLAUDE_NO_ACTIVATE=1
# The leak rig is a driven launch: the external-effect seam records opens and reveals
# instead of running them, so nothing appears on the user's desktop.
export FLAUDE_DEBUG_NO_OPEN=1
export FLAUDE_CONFIG="$CONF/config.toml"
export FLAUDE_STATE_DIR="$STATE"
export FLAUDE_RUN_DIR="$RUN"
export FLAUDE_DEBUG_INPUT="$SCRIPT"
export FLAUDE_DEBUG_QUIT_AFTER="$QUIT_AFTER"
# malloc stack logging so `leaks` can attribute entries to flaude frames
# (without it entries carry no stacks and cannot be attributed); the stack
# logs land in the throwaway dir and are removed with it.
export MallocStackLogging=1
export MallocStackLoggingDirectory="$TMP"

"$BIN" > "$TMP/app.log" 2>&1 &
APP_PID=$!

SOCKET=""
for _ in $(seq 1 150); do
  SOCKET=$(ls "$RUN"/flaude-*.sock 2>/dev/null | head -1)
  [ -n "$SOCKET" ] && break
  kill -0 "$APP_PID" 2>/dev/null || break
  sleep 0.2
done
if [ -z "$SOCKET" ]; then
  echo "leak-check: app did not boot; log tail:" >&2
  tail -20 "$TMP/app.log" >&2
  kill "$APP_PID" 2>/dev/null
  rm -rf "$TMP"
  exit 1
fi
S_START=$SECONDS
fail=0

# One reading: rss kB / open fds / threads into the named variables.
read_one() {
  local rss fd th
  rss=$(ps -o rss= -p "$APP_PID" 2>/dev/null | tr -d ' ')
  fd=$(lsof -p "$APP_PID" 2>/dev/null | wc -l | tr -d ' ')
  th=$(ps -M -p "$APP_PID" 2>/dev/null | wc -l | tr -d ' ')
  th=$((th - 1))  # ps -M prints one header line
  printf -v "$1" '%s' "${rss:-0}"
  printf -v "$2" '%s' "${fd:-0}"
  printf -v "$3" '%s' "${th:-0}"
}

# One boundary: settle, then three readings 1 s apart, one JSON line for the gate.
sample_burst() {
  local label="$1"
  local r1 f1 t1 r2 f2 t2 r3 f3 t3
  sleep "$SETTLE"
  read_one r1 f1 t1
  sleep 1
  read_one r2 f2 t2
  sleep 1
  read_one r3 f3 t3
  printf '{"label":"%s","rss":[%s,%s,%s],"fds":[%s,%s,%s],"threads":[%s,%s,%s]}\n' \
    "$label" "$r1" "$r2" "$r3" "$f1" "$f2" "$f3" "$t1" "$t2" "$t3" >> "$SAMPLES"
  echo "leak-check: $label: readings rss=${r1}/${r2}/${r3} fds=${f1}/${f2}/${f3} threads=${t1}/${t2}/${t3} (median goes to the gate)"
}

# Sleep until the boundary's scheduled second (bursts take ~8 s; the schedule
# keeps a >= 12 s window, so absolute scheduling absorbs the burst duration).
sleep_until() {
  local target="$1" delta
  delta=$((S_START + target - SECONDS))
  if [ "$delta" -lt 1 ]; then
    delta=1
  fi
  sleep "$delta"
}

sleep_until "$S_T0";          sample_burst "boot"
sleep_until "$S_T1";          sample_burst "tab round 1"
sleep_until "$S_T2";          sample_burst "tab round 2"
sleep_until "$S_T3";          sample_burst "settings"
sleep_until "$S_T4";          sample_burst "rename"

# (d) 200 hook events into the one tab.
# The text format starts with the active/pin markers, so read the id from the JSON reply.
TAB=$(FLAUDE_SOCKET="$SOCKET" "$CTL" tab list --json 2>/dev/null \
  | python3 -I -c 'import json, sys
tabs = json.load(sys.stdin)
print(tabs[0]["id"] if tabs else "")' 2>/dev/null)
HOOK_FAIL=0
HOOK_DELIVERED=0
if [ -n "$TAB" ]; then
  for _ in $(seq 1 "$CYCLES_D"); do
    printf '{"session_id":"leak-check"}' | \
      FLAUDE_SOCKET="$SOCKET" FLAUDE_TAB_ID="$TAB" "$CTL" hook claude Stop >/dev/null 2>&1 \
      || HOOK_FAIL=$((HOOK_FAIL + 1))
    sleep "$HOOK_DELAY"
  done
  echo "leak-check: $CYCLES_D hooks sent, $HOOK_FAIL failed"
  # Delivery, not just exit codes: `flaude-ctl hook` exits 0 even when nothing listened,
  # so the exit-code gate above could never fire. One more hook must show in the tab's
  # status (PreToolUse -> working) read back through the socket.
  printf '{"session_id":"leak-check"}' | \
    FLAUDE_SOCKET="$SOCKET" FLAUDE_TAB_ID="$TAB" "$CTL" hook claude PreToolUse >/dev/null 2>&1
  HOOK_STATUS=$(FLAUDE_SOCKET="$SOCKET" "$CTL" tab list --json 2>/dev/null \
    | python3 -I -c 'import json, sys
tabs = json.load(sys.stdin)
print(tabs[0]["status"] if tabs else "")' 2>/dev/null)
  if [ "$HOOK_STATUS" = "working" ]; then
    HOOK_DELIVERED=1
    echo "leak-check: hooks delivered (tab status $HOOK_STATUS)"
  else
    echo "leak-check: hooks NOT delivered (tab status '$HOOK_STATUS')"
  fi
else
  echo "leak-check: hooks skipped (no tab id from tab list)"
fi
sleep_until $((S_T5 + 12))
sample_burst "hooks"

# (e) idle: 60 s of CPU samples, the final boundary burst, then one leaks pass.
CPU1=$(ps -o %cpu= -p "$APP_PID" 2>/dev/null); sleep "$IDLE_STEP"
CPU2=$(ps -o %cpu= -p "$APP_PID" 2>/dev/null); sleep "$IDLE_STEP"
CPU3=$(ps -o %cpu= -p "$APP_PID" 2>/dev/null); sleep "$IDLE_STEP"
sample_burst "idle"
echo "leak-check: idle cpu% samples: $CPU1 $CPU2 $CPU3"
leaks "$APP_PID" > "$TMP/leaks.txt" 2>&1
LEAKS_RC=$?
grep -m1 -i 'total leaked bytes' "$TMP/leaks.txt" || echo "leak-check: leaks produced no summary"
# `leaks` exits 1 when it FINDS leaks (the gate judges those); any other failure, or no
# output at all, means it did not run, and the gate fails an empty result by itself.
if [ "$LEAKS_RC" -gt 1 ]; then
  echo "leak-check: leaks itself failed (exit $LEAKS_RC)"
  fail=1
fi

# --- shutdown through the normal path (QUIT_AFTER is the backstop) ------------------
for _ in $(seq 1 300); do
  kill -0 "$APP_PID" 2>/dev/null || break
  sleep 0.5
done
if kill -0 "$APP_PID" 2>/dev/null; then
  echo "leak-check: app did not quit; killing" >&2
  kill "$APP_PID" 2>/dev/null
fi
wait "$APP_PID" 2>/dev/null
APP_RC=$?
echo "leak-check: app exit code $APP_RC"

LEFT=$(pgrep -fl "target/debug/flaude" || true)
if [ -n "$LEFT" ]; then
  echo "leak-check: leftover processes: $LEFT"
  fail=1
fi

if [ "$APP_RC" -eq 77 ]; then
  echo "leak-check: driver could not get a key window (SKIP)"
  rm -rf "$TMP"
  exit 77
fi
if [ "$APP_RC" -ne 0 ]; then
  echo "leak-check: app/drive failed (exit $APP_RC):"
  grep -m5 -i "FAILED\|panic\|error" "$TMP/app.log" || true
  fail=1
fi
if [ "$HOOK_FAIL" -gt 4 ]; then
  echo "leak-check: too many hook failures ($HOOK_FAIL/$CYCLES_D)"
  fail=1
fi
if [ "$HOOK_DELIVERED" -ne 1 ]; then
  echo "leak-check: the hook phase was not verified (no status change in the tab)"
  fail=1
fi

# --- the gate: medians of 3, whole-run drift, real leak entries only ---------------
if python3 -I scripts/leak-gate.py --samples "$SAMPLES" --leaks "$TMP/leaks.txt"; then
  echo "leak-check: gate PASS"
else
  echo "leak-check: gate FAIL"
  fail=1
fi

if [ "$fail" -ne 0 ] && [ -s "$TMP/leaks.txt" ]; then
  # Keep the evidence: the throwaway dir is removed below, and a leak is only fixable with
  # its stack.
  KEEP="${TMPDIR:-/tmp}/flaude-leaks-last.txt"
  cp "$TMP/leaks.txt" "$KEEP" && echo "leak-check: the leaks report is kept at $KEEP"
fi
rm -rf "$TMP"
if [ "$fail" -eq 0 ]; then
  echo "leak-check: PASS"
fi
exit "$fail"
