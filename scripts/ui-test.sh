#!/usr/bin/env bash
# ui-test.sh <script.ui> — run one input-driver script (SPEC §11.4) against a debug build.
#
# Builds the debug app if needed, launches it with throwaway state/run/config/home
# directories (nothing real is read or written), plays the script through
# FLAUDE_DEBUG_INPUT, waits for the app to exit and exits with the app's status
# (non-zero when any `expect-*` failed). Script header directives:
#
#   # tabs: <n>          open n tabs in total (FLAUDE_DEBUG_TABS opens n-1 extra, each
#                       activated as it opens, so the LAST tab is active at launch)
#   # cfg: <toml>        one extra line for the temp config.toml (repeatable)
#   # cfg-read-only: on  move the temp config.toml into a read-only directory before the launch
#   # cfg-dir-missing: on  point FLAUDE_CONFIG at a file whose directory does not exist yet
#                       (a fresh install; the first Settings write creates it)
#   # ghostty-cfg: <line> one line for the throwaway HOME's Ghostty config (repeatable)
#   # ghostty-theme: <name>  one theme file in the throwaway HOME's user themes dir
#                       (repeatable); its colours are background #102030 / foreground #eeeeee
#   # needs: active-window  the script drives the mouse; runs only while the user is idle
#                          (HID idle > 120 s) with a real key window, else SKIPs (exit 77):
#                          NSTableView click tracking, hover and clicks in the header band
#                          all refuse to run while the app is inactive, and activating the
#                          app would steal the user's keyboard focus.
#   # state-file: <path> seed the throwaway state dir with this state.json (restore tests)
#   # lock-holder: on    hold instance.lock while the app runs, so the app is a guest
#   # expect-state-untouched: on  fail when the app rewrote state.json
#   # expect-state-tabs: <n>  after the app exits, fail unless state.json lists n tabs
#                       (a SIGTERM/SIGHUP save must still write the pending change)
#   # check-file: <path> after the app exits, fail unless <path> exists (created by the
#                       script typing a shell command that writes it)
#   # jobs-fixture: <dir>  copy scripts/ui-tests/<dir>'s job folders into the throwaway
#                       jobs dir before the launch (the boot prune of SPEC §3.19.7); each
#                       folder's `age-days` file says how old the job is, and its meta.json
#                       may carry __START_MS__, replaced with the matching start time
#   # env: <VAR>=<value>  one environment variable for the app launch (repeatable), e.g.
#                       `SHELL=/usr/bin/false` for a shell that dies at once
#   # cleanup: <command>  shell command run after the app exits (repeatable), for killing
#                       fake load processes the script started inside its tabs; a failing
#                       command fails the run. Target only pids the script started by
#                       matching a unique argument (for example `yes flaudefakeload`).
#
# A hung app is killed after $FLAUDE_UI_TIMEOUT seconds (default 60) and reported as a
# failure (exit 124).
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
if [ "$#" -ne 1 ]; then
    echo "usage: $0 <script.ui>" >&2
    exit 2
fi
SCRIPT="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
if [ ! -f "$SCRIPT" ]; then
    echo "no such script: $SCRIPT" >&2
    exit 2
fi

APP="$ROOT/target/debug/flaude"
# Always (re)build: an incremental no-op cargo build is fast, and skipping it would run a
# stale binary when only sources changed (cargo test does not refresh this artifact).
# `scripts/ui-test-all.sh` builds once and sets FLAUDE_UI_NO_BUILD so parallel runs do not
# all queue on cargo's build lock.
if [ -z "${FLAUDE_UI_NO_BUILD:-}" ]; then
    echo "== building debug app ==" >&2
    (cd "$ROOT" && cargo build) >&2 || exit 1
fi

# A run started from inside a Flaude tab inherits that tab's FLAUDE_* variables (socket,
# ctl, tab id, state dirs). Clear them so a test app can never reach the user's own app.
unset FLAUDE_SOCKET FLAUDE_CTL FLAUDE_TAB_ID FLAUDE_CONFIG FLAUDE_STATE_DIR FLAUDE_RUN_DIR \
    FLAUDE_JOBS_DIR FLAUDE_DEBUG_TABS FLAUDE_NO_ACTIVATE FLAUDE_DEBUG_NO_OPEN

TIMEOUT="${FLAUDE_UI_TIMEOUT:-60}"
T="$(mktemp -d /tmp/uit.XXXXXX)"

# Remove the throwaway dir. A read-only config dir (`# cfg-read-only: on`) is made
# writable first, or it would survive every run.
remove_temp_dir() {
    chmod -R u+w "$T" 2>/dev/null
    rm -rf "$T"
}
mkdir -p "$T/state" "$T/run" "$T/home"
# The jobs dir must be private (mode 700), like the real one: the app refuses a jobs
# directory with loose permissions (SPEC §3.19.3).
mkdir -m 700 "$T/jobs"
LOG="$T/app.log"
ERR="$T/app.err"
RESULT="$T/result"

# Header directives.
TABS_TOTAL="$(grep -m1 '^# tabs:' "$SCRIPT" | sed 's/^# tabs:[[:space:]]*//')"
TABS_TOTAL="${TABS_TOTAL:-1}"
EXTRA_TABS=$(( TABS_TOTAL - 1 ))
NEEDS_ACTIVE="$(grep -m1 '^# needs:' "$SCRIPT" | sed 's/^# needs:[[:space:]]*//')"
CHECK_FILES="$(grep '^# check-file:' "$SCRIPT" | sed 's/^# check-file:[[:space:]]*//' | tr '\n' ' ')"
# A marker left behind by an interrupted earlier run would make this run pass without the
# script ever creating it: start from none.
for marker in $CHECK_FILES; do
    rm -f "$marker"
done
# `# cfg-file: <path>` starts from a whole TOML file (comments, unknown keys) instead of the
# synthesized `[general]` + `# cfg:` lines; relative paths resolve against the script.
CFG_FILE="$(grep -m1 '^# cfg-file:' "$SCRIPT" | sed 's/^# cfg-file:[[:space:]]*//')"
if [ -n "$CFG_FILE" ]; then
    case "$CFG_FILE" in
        /*) ;;
        *) CFG_FILE="$(dirname "$SCRIPT")/$CFG_FILE" ;;
    esac
    cp "$CFG_FILE" "$T/config.toml" || exit 1
else
    {
        echo "[general]"
        while IFS= read -r line; do
            echo "${line#\# cfg:}"
        done < <(grep '^# cfg:' "$SCRIPT")
    } > "$T/config.toml"
fi

# `# cfg-read-only: on` moves the temp config.toml into a read-only directory (mode 555)
# before the launch, so a script can check what a Settings write does when the file cannot
# be replaced (the writer creates a temp file next to the target, so the directory is what
# must refuse).
CFG_PATH="$T/config.toml"
if grep -q '^# cfg-read-only: *on' "$SCRIPT"; then
    mkdir "$T/ro" && mv "$T/config.toml" "$T/ro/config.toml" && chmod 555 "$T/ro"
    CFG_PATH="$T/ro/config.toml"
fi

# `# cfg-dir-missing: on` points the app at a config file whose directory does not exist
# yet: a fresh install has no ~/.config/flaude until the first Settings write creates it.
if grep -q '^# cfg-dir-missing: *on' "$SCRIPT"; then
    rm -f "$T/config.toml"
    CFG_PATH="$T/fresh/config.toml"
fi

# `# state-file: <path>` seeds the throwaway state dir with a ready-made state.json, so a
# script can assert what a launch restores without relaunching (SPEC §3.17.5).
STATE_FILE="$(grep -m1 '^# state-file:' "$SCRIPT" | sed 's/^# state-file:[[:space:]]*//')"
if [ -n "$STATE_FILE" ]; then
    case "$STATE_FILE" in
        /*) ;;
        *) STATE_FILE="$(dirname "$SCRIPT")/$STATE_FILE" ;;
    esac
    cp "$STATE_FILE" "$T/state/state.json" || exit 1
fi

# `# expect-state-untouched: on` records state.json's content checksum before the launch and
# fails when the app changed it (a guest must leave the owner's file alone, §3.17.4).
UNTOUCHED="$(grep -m1 '^# expect-state-untouched:' "$SCRIPT" | sed 's/^# expect-state-untouched:[[:space:]]*//')"
STATE_STAT_BEFORE=
if [ "$UNTOUCHED" = "on" ]; then
    # A content checksum, not mtime and size: a rewrite of the same size within the same
    # second would be invisible to those.
    STATE_STAT_BEFORE="$(cksum < "$T/state/state.json" 2>/dev/null)"
fi

# `# lock-holder: on` starts a tiny helper that holds the state dir's instance.lock before
# the app launches, so the app has to be a guest (SPEC §3.17.4). It is killed after the run.
LOCK_HOLDER="$(grep -m1 '^# lock-holder:' "$SCRIPT" | sed 's/^# lock-holder:[[:space:]]*//')"
HOLDER_PID=
if [ "$LOCK_HOLDER" = "on" ]; then
    "$ROOT/target/debug/hold-lock" "$T/state" >"$T/holder.log" 2>&1 &
    HOLDER_PID=$!
    HOLDER_WAIT=0
    until grep -q '^held$' "$T/holder.log" 2>/dev/null; do
        if [ "$HOLDER_WAIT" -ge 50 ]; then
            echo "ui-test: FAIL (the lock holder never took the lock)" >&2
            kill -9 "$HOLDER_PID" 2>/dev/null
            exit 1
        fi
        sleep 0.1
        HOLDER_WAIT=$(( HOLDER_WAIT + 1 ))
    done
fi

# `# ghostty-cfg: <line>` writes one line into the throwaway HOME's Ghostty config
# ($HOME/.config/ghostty/config), repeatable — for theme-resolution fixtures (SPEC
# §3.14.3). Never touches the user's real Ghostty config.
# `# claude-config: on` gives the throwaway HOME a Claude Code config directory with a small
# settings.json, as an installed Claude Code has; without it there is no `~/.claude` at all
# (hooks tests, SPEC §3.8.5). The real `~/.claude` is never involved: HOME is the throwaway.
if grep -q '^# claude-config: on' "$SCRIPT"; then
    mkdir -p "$T/home/.claude"
    echo '{"model":"test-model"}' > "$T/home/.claude/settings.json"
fi
# `# home-file: <path under HOME> <fixture>` copies scripts/ui-tests/<fixture> to that path in
# the throwaway HOME (a transcript for the sub-agent viewer, SPEC §3.18); repeatable.
HOME_FILES="$(grep '^# home-file:' "$SCRIPT" | sed 's/^# home-file:[[:space:]]*//')"
while IFS= read -r home_file; do
    [ -z "$home_file" ] && continue
    destination="${home_file%% *}"
    fixture="${home_file#* }"
    mkdir -p "$(dirname "$T/home/$destination")"
    cp "$(dirname "$SCRIPT")/$fixture" "$T/home/$destination"
done <<HOME_FILE_LINES
$HOME_FILES
HOME_FILE_LINES

GHOSTTY_LINES="$(grep '^# ghostty-cfg:' "$SCRIPT" | sed 's/^# ghostty-cfg:[[:space:]]*//')"
if [ -n "$GHOSTTY_LINES" ]; then
    mkdir -p "$T/home/.config/ghostty"
    printf '%s\n' "$GHOSTTY_LINES" > "$T/home/.config/ghostty/config"
fi

# `# ghostty-theme: <name>` writes one theme file into the throwaway HOME's user themes
# dir ($HOME/.config/ghostty/themes/<name>), repeatable — a theme only Ghostty's user
# location would find (SPEC §3.14.3). Never touches the user's real themes.
GHOSTTY_THEMES="$(grep '^# ghostty-theme:' "$SCRIPT" | sed 's/^# ghostty-theme:[[:space:]]*//')"
if [ -n "$GHOSTTY_THEMES" ]; then
    mkdir -p "$T/home/.config/ghostty/themes"
    while IFS= read -r theme_name; do
        [ -z "$theme_name" ] && continue
        printf 'background = #102030\nforeground = #eeeeee\n' > "$T/home/.config/ghostty/themes/$theme_name"
    done <<THEME_LINES
$GHOSTTY_THEMES
THEME_LINES
fi

echo "== ui-test: $(basename "$SCRIPT") (tabs: $TABS_TOTAL) ==" >&2

ACTIVATE=
if [ "$NEEDS_ACTIVE" = "active-window" ]; then
    IDLE="$(ioreg -c IOHIDSystem | awk '/HIDIdleTime/ {print $NF/1000000000; exit}')"
    IDLE="${IDLE:-0}"
    if ! awk "BEGIN{exit !($IDLE > 120)}"; then
        echo "ui-test: SKIP (needs an active/key window; user is active, idle ${IDLE}s)" >&2
        remove_temp_dir
        exit 77
    fi
    ACTIVATE=1
fi

if [ -n "$ACTIVATE" ]; then
    echo "ui-test: user idle ${IDLE}s; running with a real key window" >&2
    unset FLAUDE_NO_ACTIVATE
else
    export FLAUDE_NO_ACTIVATE=1
fi

# Every driven launch is desktop-silent by default: the external-effect seam records
# opens, reveals and beeps instead of running them, so a test run can never open an
# editor, Finder window or sound on the user's machine, and no script has to remember
# it. The record is what `expect-opened` asserts on (SPEC §11.4).
export FLAUDE_DEBUG_NO_OPEN=1

# `# jobs-fixture: <dir>` copies fixture job folders into the throwaway jobs dir before
# the launch, so the boot prune (SPEC §3.19.7) sees them. Each copied folder may carry an
# `age-days` file; it is replaced by a matching `start_ms` in meta.json, so a fixture
# never grows stale on disk.
JOBS_FIXTURES="$(grep '^# jobs-fixture:' "$SCRIPT" | sed 's/^# jobs-fixture:[[:space:]]*//')"
while IFS= read -r fixture; do
    [ -z "$fixture" ] && continue
    case "$fixture" in
        /*) ;;
        *) fixture="$(dirname "$SCRIPT")/$fixture" ;;
    esac
    cp -R "$fixture"/ "$T/jobs/"
    for meta in "$T/jobs"/*/meta.json; do
        [ -f "$meta" ] || continue
        age_file="$(dirname "$meta")/age-days"
        [ -f "$age_file" ] || continue
        age_days="$(cat "$age_file")"
        rm -f "$age_file"
        start_ms=$(( ($(date +%s) - age_days * 86400) * 1000 ))
        sed -i '' "s/__START_MS__/${start_ms}/" "$meta"
    done
done <<JOBS_LINES
$JOBS_FIXTURES
JOBS_LINES

# The app's jobs dir is always a throwaway one (SPEC §3.19.3): nothing a test writes ever
# lands in the user's Application Support.
export FLAUDE_JOBS_DIR="$T/jobs"

# `# env: <VAR>=<value>` lines add environment variables for the launch.
while IFS= read -r env_line; do
    [ -z "$env_line" ] && continue
    export "${env_line?\# env: line needs VAR=value: $env_line}"
done <<ENV_LINES
$(grep '^# env:' "$SCRIPT" | sed 's/^# env:[[:space:]]*//')
ENV_LINES

FLAUDE_STATE_DIR="$T/state" \
FLAUDE_RUN_DIR="$T/run" \
FLAUDE_CONFIG="$CFG_PATH" \
FLAUDE_DEBUG_INPUT="$SCRIPT" \
FLAUDE_DEBUG_INPUT_RESULT="$RESULT" \
FLAUDE_DEBUG_TABS="$EXTRA_TABS" \
PATH="$ROOT/target/debug:$PATH" \
HOME="$T/home" \
"$APP" >"$LOG" 2>"$ERR" &
PID=$!

STATUS=124
# The loop ticks every 0.2 s, so the budget is TIMEOUT seconds = TIMEOUT*5 ticks.
WAITED=0
TIMED_OUT=0
LIMIT=$(( TIMEOUT * 5 ))
while kill -0 "$PID" 2>/dev/null; do
    if [ "$WAITED" -ge "$LIMIT" ]; then
        echo "ui-test: timed out after ${TIMEOUT}s, killing" >&2
        kill "$PID" 2>/dev/null
        sleep 1
        kill -9 "$PID" 2>/dev/null
        TIMED_OUT=1
        break
    fi
    sleep 0.2
    WAITED=$(( WAITED + 1 ))
done
wait "$PID" 2>/dev/null && STATUS=0 || STATUS=$?
# A SIGTERM the app handles (it saves and exits 0) is still a timeout for the runner.
[ "$TIMED_OUT" = 1 ] && STATUS=124

# `# cleanup:` lines run whether the app passed, failed or timed out: the fake load must
# never survive the test. `$ROOT/target/debug` is on the app's PATH, so scripts can drive
# `flaude-ctl` from a tab.
CLEANUPS="$(grep '^# cleanup:' "$SCRIPT" | sed 's/^# cleanup:[[:space:]]*//')"
while IFS= read -r cleanup_command; do
    [ -z "$cleanup_command" ] && continue
    if ! sh -c "$cleanup_command"; then
        echo "ui-test: cleanup failed: $cleanup_command" >&2
        STATUS=1
    fi
done <<CLEANUP_LINES
$CLEANUPS
CLEANUP_LINES

if [ -n "$HOLDER_PID" ]; then
    kill -9 "$HOLDER_PID" 2>/dev/null
    wait "$HOLDER_PID" 2>/dev/null
fi

if [ "$UNTOUCHED" = "on" ]; then
    STATE_STAT_AFTER="$(cksum < "$T/state/state.json" 2>/dev/null)"
    if [ "$STATE_STAT_AFTER" != "$STATE_STAT_BEFORE" ]; then
        echo "ui-test: FAIL (state.json changed: $STATE_STAT_BEFORE -> $STATE_STAT_AFTER)" >&2
        STATUS=1
    fi
fi

# `# expect-state-tabs: <n>` counts the tab entries in the throwaway state.json after the
# app exits (each saved tab has one "id" key; the signal save, §8.1.1, is checked this way).
EXPECT_STATE_TABS="$(grep -m1 '^# expect-state-tabs:' "$SCRIPT" | sed 's/^# expect-state-tabs:[[:space:]]*//')"
if [ -n "$EXPECT_STATE_TABS" ]; then
    SAVED_TABS="$(grep -o '"id":' "$T/state/state.json" 2>/dev/null | wc -l | tr -d ' ')"
    if [ "$SAVED_TABS" != "$EXPECT_STATE_TABS" ]; then
        echo "ui-test: FAIL (state.json lists $SAVED_TABS tabs, want $EXPECT_STATE_TABS)" >&2
        STATUS=1
    fi
fi

if [ "$STATUS" -eq 124 ]; then
    echo "ui-test: FAIL (timeout)" >&2
elif [ -f "$RESULT" ]; then
    # the driver writes "skip (<reason>)": match the prefix, the reason is for humans
    if grep -q '^skip' "$RESULT"; then
        echo "ui-test: SKIP ($(cat "$RESULT"))" >&2
        remove_temp_dir
        exit 77
    elif grep -q '^ok$' "$RESULT"; then
        echo "ui-test: PASS" >&2
    else
        echo "ui-test: FAIL ($(cat "$RESULT"))" >&2
    fi
elif [ "$STATUS" -ne 0 ]; then
    echo "ui-test: FAIL (exit $STATUS)" >&2
else
    echo "ui-test: app exited 0 without a result file (missing quit?)" >&2
    STATUS=1
fi

for f in $CHECK_FILES; do
    if [ ! -f "$f" ]; then
        echo "ui-test: FAIL (check-file missing: $f)" >&2
        STATUS=1
    else
        rm -f "$f"
    fi
done

# `# expect-lines: <path>`: every non-empty line of the file must survive byte-identical in
# the temp config.toml (comment/unknown-key preservation, SPEC §3.14.6e).
EXPECT_LINES="$(grep -m1 '^# expect-lines:' "$SCRIPT" | sed 's/^# expect-lines:[[:space:]]*//')"
if [ -n "$EXPECT_LINES" ]; then
    case "$EXPECT_LINES" in
        /*) ;;
        *) EXPECT_LINES="$(dirname "$SCRIPT")/$EXPECT_LINES" ;;
    esac
    if [ ! -f "$EXPECT_LINES" ]; then
        # A typo in the path must not turn into "every line survived".
        echo "ui-test: FAIL (expect-lines file missing: $EXPECT_LINES)" >&2
        STATUS=1
    else
        while IFS= read -r line; do
            [ -z "$line" ] && continue
            if ! grep -qxF -- "$line" "$CFG_PATH"; then
                echo "ui-test: FAIL (line not preserved: $line)" >&2
                STATUS=1
            fi
        done < "$EXPECT_LINES"
    fi
fi

if [ "$STATUS" -ne 0 ]; then
    echo "--- app stderr ($ERR) ---" >&2
    tail -40 "$ERR" >&2
    echo "--- app log ($LOG) ---" >&2
    tail -20 "$LOG" >&2
    echo "--- temp dir kept for inspection: $T ---" >&2
    exit "$STATUS"
fi

remove_temp_dir
exit "$STATUS"
