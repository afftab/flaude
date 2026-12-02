# Flaude: working rules

All agents: read `AGENTS.md` first (what to do and never touch while testing; the owner runs the installed app).

Native macOS terminal (Rust + AppKit via objc2) embedding libghostty. A tabs sidebar; one Ghostty terminal per tab.
`SPEC.md` is the source of truth. Read the sections relevant to your change before editing.

## Non-negotiables
- No git worktrees or git features in the product (SPEC §1.2).
- Visuals follow SPEC §3.7 exactly: all colours, fonts, and sizes come from `crates/flaude/src/theme.rs`.
- State follows SPEC §7.1.3: `TabStore` is the single source of truth; views never own state.

## Code quality (SPEC §11.2)
- Human-readable code. One statement per line. No condensed one-liners or clever combinator chains.
- Complexity gates: cognitive complexity ≤ 12, functions ≤ 60 lines, nesting ≤ 4, ≤ 6 params.
- No crate-level `#![allow(...)]`. A targeted `#[allow]` needs a comment saying why.
- `//!` doc at the top of every module; `///` on non-trivial pub items; `// SAFETY:` on every `unsafe` block.
- Resource-efficient: event-driven, no polling timers, granular UI updates, no per-keystroke allocations beyond need.

## Commands
- `make ghostty`: build the pinned libghostty (cached).
- `make check` (about 20 s when built): fmt + clippy (`-D warnings`, includes the complexity gates) for the debug AND the release profile (debug-only seams must be gated with `cfg(debug_assertions)`; a release warning fails it) + tests + the leak-gate self-test + the cyclomatic-complexity gate. Must pass before you report done.
- `make ui-test` (about 100 s): run every `scripts/ui-tests/*.ui` through the in-process input driver (below), `$FLAUDE_UI_JOBS` (default 4) at a time. Scripts marked `# needs: active-window` or `# serial: on` run one at a time afterwards. It lists skipped and failed scripts by name; a skip means the script did NOT run (see `docs/manual-tests/ACTIVE-WINDOW.md`).
- `make complexity`: cyclomatic-complexity report (`scripts/complexity.py`, stdlib-only,
  `python3 -I`). Informational; exits non-zero when a function is over the hard limit 15
  (target ≤ 10, SPEC-proposal §11.2 — see docs/BACKLOG.md for the current over-10 list).
- `scripts/leak-check.sh`: debug-only leak gate (about 4-5 minutes; `LEAK_QUICK=1` runs a smaller version in about 3 minutes for day-to-day work, the full run is for releases). Drives one debug app
  through two rounds of 40 tab open/close cycles, 40 Settings open/close, 40 rename
  cycles, 200 hook events and 60 s idle. At every phase boundary it settles, takes three
  RSS/fds/threads readings 1 s apart, and `scripts/leak-gate.py` (python3 -I, stdlib)
  gates on the MEDIAN of each triple over the whole run: final idle vs post-round-1
  baseline (fds +12 / threads +6 allowed), fds or threads rising at EVERY boundary, final
  idle RSS under 1.5x the baseline, and only real `leaks` entries (`Leak:` / `ROOT LEAK:`
  blocks) whose stack mentions Flaude — header lines never count. Prints the series as a
  compact table. The app runs with MallocStackLogging so entries carry Flaude frames. Uses
  throwaway HOME/state/run/config dirs and never activates the app. Gate self-test (part of
  `make check`): `python3 -I scripts/leak-gate.py --self-test`. The gate reads `leaks` report version 4 (stack
  sections above the entries) and counts Objective-C leaks (`ROOT LEAK: <Class 0x..>`) and
  cycles (`ROOT CYCLE:`) as well as raw blocks; a `leaks` run with no summary fails; the first
  cycle of every drive phase asserts its effect. A failing run keeps the report in
  `$TMPDIR/flaude-leaks-last.txt`.
- Dev screenshots: `FLAUDE_DEBUG_TABS=<n>` opens extra tabs. Set `FLAUDE_NO_ACTIVATE=1` so a test launch does not steal focus from the user.
- Launch hygiene for agents: a `trap 'kill $APP_PID' EXIT` does NOT reliably fire in the agent shell (it waits on background jobs first). Kill the app explicitly at the end of the script body, then verify with `pgrep -fl "target/(debug|release)/flaude|target/Flaude.app"` and remove temp dirs.

## UI regression tests (input driver, SPEC §11.4)
**Verify UI behaviour with the driver, not only with debug hooks**: a debug hook calls one code
path directly and proves nothing about real AppKit event dispatch (responder chain, key
equivalents, field editors, tracking loops). The driver posts real `NSEvent`s into the app's own
queue, so menu matching, focus and click tracking all run for real. Use it for any change to
input handling, focus, the sidebar, or menus.

- Run one script: `scripts/ui-test.sh scripts/ui-tests/<name>.ui`; run all: `make ui-test`.
  The runner always runs an incremental `cargo build` first, launches the debug app with
  `FLAUDE_NO_ACTIVATE=1`, `FLAUDE_DEBUG_NO_OPEN=1` (the external-effect seam records every
  open/reveal/beep instead of running it, so a test launch never touches the user's
  desktop) and throwaway HOME/state/run/config dirs, waits for the app to exit
  (timeout `$FLAUDE_UI_TIMEOUT`, default 60 s), and deletes its temp dir on PASS (kept and
  printed on FAIL). Exit 0 = pass, 77 = skipped, anything else = fail.
- A `.ui` script is one command per line; `#` starts a comment; quoted arguments keep spaces
  (`\"` escapes a quote); coordinates are window points from the **top-left**. Commands
  (every command the parser accepts, `crates/flaude/src/debug_input/script.rs`):
  `wait <ms>`; `click <x> <y> [count]` (count 2 = real double click), `rightclick <x> <y>`,
  `move <x> <y>`, `drag <x1> <y1> <x2> <y2>` (real mouse events); `key <chord>` (e.g.
  `cmd+shift+r`, `ctrl+tab`, `return`, `escape`, `delete`, `left`…`f12`), `type <text>`;
  `click-row <row> [count]`, `click-title <tab> [count]`, `menu-item "<Menu>" "<Item>"`;
  `target-window <title>` (point later `click`/`move`/`scroll` at another window);
  `click-id <identifier>` (real click on an accessibility identifier, `settings.…`; falls
  back to the control's action path when it is scrolled out of view); `set-switch <id>
  on|off`, `set-segment <id> <index>`, `select-popup <id> <item>`, `set-stepper <id> <value>`
  (through the control's action path); `expect-switch <id> on|off` (the control's own state); `scroll <delta>` (precise scroll-wheel swipes,
  positive = down; no current script uses it — the trimmed Settings window does not
  scroll); `activate [title]` (real click into the
  main window's — or the titled window's — title bar so macOS activates the app; needed
  because cooperative activation denies background launches); `expect-title <tab> <text>`,
  `expect-focus terminal|field`, `expect-close <row>`, `expect-tabs <n>`,
  `set-agent-kind <tab> <kind>` (put a tab into `claude`, `codex`, `gemini`, `opencode`,
  `aider`, `amp`, `prime-agent`, `other` or `shell` without starting a real agent; §3.8.2),
  `expect-agent-kind <tab> <kind>`,
  `job-fake <id> running|done|failed|lost` (write a fixture job folder in
  `FLAUDE_JOBS_DIR` and open its worker tab through the real `tab.new` request path;
  `running` holds the job's flock until a later `job-fake` ends it; §3.19),
  `expect-job-state <tab> <state>` (`pending|running|done|failed|lost`, §3.19.6),
  `expect-job-folder <id> present|gone` (§3.19.7), `expect-sidebar shown|hidden`,
  `expect-window <title> shown|hidden`,
  `expect-key-window <title-or-id>`, `expect-main-window <title-or-id>`,
  `expect-enabled <id> true|false`, `expect-row-height <pt>` (the table's real height of row 0: the row height plus the 2 pt gap: 42 for a two-line row, 32 for a one-line row),
  `expect-frame <id> <x> <y> <w> <h>`, `expect-config <key> <value>`,
  `expect-config-text <substring>`, `expect-override-theme <line|none>`,
  `expect-theme-bg <hex>`, `expect-appearance system|light|dark`,
  `expect-visible <id>`, `expect-header-title <text>` (the header row above the terminal
  pane, SPEC §3.2.5; empty text asserts hidden), `expect-surface-scheme <tab>
  light|dark` (the colour scheme a tab's surface was given, SPEC §3.14.3), `expect-notice
  <text>` (the config-notice pill, SPEC §4.3.2b; empty text asserts hidden), `expect-cwd
  <tab> <path>` (the tab's stored working directory, which follows the shell's `cd`,
  SPEC §3.4.2), `expect-notify-delivered <count>` (notifications posted and not yet cleared,
  the notifier's mirror of Notification Center), `expect-badge <count>` (the Dock badge,
  SPEC §7.7.4), `open-url <url>` (handles the real `Action::OpenUrl`, a cmd-click's path;
  fails when the open starts inside the call — the deferral proof),
  `expect-open-url <count>` (how many opens started: the runner suppresses every launch,
  so `open_url` counts and records itself instead of asking or opening) and
  `expect-opened <open|reveal> <substring>` (the external-effect seam recorded a
  suppressed request of that kind whose target contains the substring — the proof a
  scripted click never really opened, revealed or beeped on the user's desktop),
  `secure-input <tab> on|off`
  (the SECURE_INPUT action path), `expect-secure-wanted <tab> on|off` (the tab's request is
  still remembered) and `expect-secure-input on|off` (whether it is applied — off while the
  app is inactive), `expect-find shown|hidden` / `expect-find-text <text>` /
  `expect-find-searches <count>` (the find pill's visibility, its field text, and how many
  debounced searches ran — after Find closed none may run), `expect-divider shown|hidden` (the pinned-group divider, §3.17.2),
  `expect-header-dot shown|hidden` (the header's hue dot, shown only with the active tab's
  hue in the current theme, §3.16.3c), `expect-row-editable <row> true|false` (a row's rename
  state), `expect-banner <text>` (the exit banner's text, empty = none, a trailing `*`
  matches any ending), `hover-row <row>` (hover through the sidebar's own path, no key
  window needed), `expect-samples <min> <max>`, `mark-samples` / `expect-samples-since <min> <max>` (samples taken since the mark: `0 0` proves nothing samples while the panel is closed), `expect-width <identifier> <pt>` (e.g. `sidebar`), `expect-activity <field> <min> <max>`,
  `expect-pinned <tab> true|false`, `expect-tab-color <tab> <slot>` (the palette slot,
  SPEC §3.16.2), `expect-tab-order <titles…>` (the visual order, pinned first,
  §3.17.2); `signal TERM|HUP` (deliver the signal to the app: the signal source saves the
  session and exits 0, §8.1.1; ends the script like `quit`, `# expect-state-tabs` checks the
  file); `quit` (required;
  exits 0 on no failures, non-zero otherwise).
- Header directives the runner reads: `# tabs: <n>` (open n tabs via `FLAUDE_DEBUG_TABS`;
  note the LAST tab is active at launch), `# cfg: <toml>` (extra config line, repeatable),
  `# cfg-file: <path>` (start from a whole TOML file), `# ghostty-cfg: <line>` (one line
  of the throwaway HOME's Ghostty config, repeatable — theme-resolution fixtures; never
  the user's real config), `# ghostty-theme: <name>` (one theme file in the throwaway
  HOME's user themes dir, repeatable — exercises the user-theme catalogue; never the
  user's real themes), `# cfg-read-only: on` (the temp config.toml sits in a read-only
  directory, so a Settings write fails), `# cfg-dir-missing: on` (the config file's
  directory does not exist yet: a fresh install), `# env: <VAR>=<value>` (one environment
  variable for the launch, repeatable), `# check-file: <path>` (fail unless
  the file exists after the app exits), `# cleanup: <command>` (shell command run after the
  app exits, repeatable, for killing fake-load processes; failure fails the run),
  `# expect-lines: <path>` (every non-empty line must survive in the temp config.toml),
  `# state-file: <path>` (seed the throwaway state dir with this state.json; restore
  tests), `# jobs-fixture: <dir>` (copy job folders from
  `scripts/ui-tests/<dir>` into the throwaway `FLAUDE_JOBS_DIR` before the launch; each
  folder's `age-days` file is replaced by a matching `start_ms` in its meta.json, so
  prune fixtures never grow stale; §3.19.7), `# lock-holder: on` (hold `instance.lock` while the app runs, so the app
  boots as a guest, SPEC §3.17.4), `# expect-state-untouched: on` (fail when the app
  rewrites `state.json`), `# expect-state-tabs: <n>` (fail unless the throwaway
  `state.json` lists n tabs after the exit) and `# needs: active-window` (see below).
- Idle gate: scripts marked `# needs: active-window` drive the mouse — NSTableView click
  tracking, hover and header clicks only work with a real key window. They run only when the
  user is idle (HID idle > 120 s), else they SKIP (exit 77). Never activate the app to work
  around this while the user is at the keyboard. The driver itself also SKIPs (exit 77)
  when the app could not get key status: a session locked on idle (screen lock "immediate")
  denies cooperative activation to background-spawned apps, and a window that is not key
  delivers no mouse-tracking events at all.
- The driver exists only in debug builds (`cfg(debug_assertions)`), documented at the top of
  `crates/flaude/src/debug_input/mod.rs`; the parser is pure and unit-tested in
  `debug_input/script.rs`.
