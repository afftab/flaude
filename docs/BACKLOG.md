# Backlog

(Updated 2026-12-01.)

## Open

Work still to do, most urgent first. Each item says how it was found.

1. **Record what Claude Code reports on Esc / cancelled tools.** The docs say `Stop` does not run after a user
   interrupt and that cancelling a running tool does not fire `PostToolUseFailure` either, so which events (if
   any) reach the reducer on Esc is unconfirmed; the tab could stay Working until the next prompt.
   `docs/manual-tests/M8-title-and-background.md` §4 asks for the observed hook sequence; correct the reducer
   from facts (SPEC 3.12.4). Found from the hooks documentation while writing that manual-test checklist.
2. **Calibrate `sidebar.title_status`** (SPEC 3.13) with a real capture made with `FLAUDE_LOG_TITLES`, then
   decide whether the default can become true. Found when the field was written: it ships conservative because
   no real capture existed yet.
3. **Codex per-tool activity for sub-agents** is not available from the documented hook payloads (SPEC 3.9.2).
   Found against the payload documentation while wiring the agent kinds.
4. **Real mouse interaction is unverified for the context menu and drag.** Detach from Parent, drag among
   siblings and click-to-select were verified through the same code paths (debug hooks and unit tests);
   synthetic mouse events do not reach AppKit here. `docs/manual-tests/M9-spawned-tabs.md` covers them for a
   human. Found while verifying those features through the debug hooks.
5. **Worker jobs: prune keeps `lost` jobs.** Only `done`/`failed` folders older than 7 days are deleted at
   launch (SPEC 3.19.7 names running/pending as never-deleted; lost was left in place conservatively).
   Decide whether lost jobs should prune too, then align the store and the `worker-job-prune.ui` fixture.
   Found in the T31 report while finishing M15.
6. **Worker jobs: Ctrl-C (SIGINT) is not forwarded.** `run-job` forwards SIGTERM/SIGHUP to the harness's
   process group; typing Ctrl-C in a worker tab kills the wrapper (the job reads `lost`) but leaves the
   harness's process group running. Same one-line follow-up as the SIGTERM forwarder if the owner wants it.
   Found in the T31 report while finishing M15.
7. **A failed/lost worker does not bump the Dock badge.** SPEC 3.19.6 names only the sidebar row mark;
   the badge counts tabs that need input. Decide whether a failed/lost worker should count. Found in the
   T32 report while finishing M15.

## Parked

- **File / diff viewer for agent changes (parked 2026-11-29, owner: "let's stall this one")**: the sub-agent
  viewer (SPEC §3.18) shows what an agent did; the natural next step is a **Changes** tab with a per-file diff.
  Build it from the agent's own `Edit` / `MultiEdit` / `Write` tool calls in the transcript (old and new strings
  are in the call), with an in-process diff (Myers), not from `git diff`: SPEC §1.2 rules git features out. Open
  questions when it returns: a diff for the main agent's tab too (the same parser), large `Write` calls, and how
  a file edited several times is summarised.
- **Sub-agent viewer follow-ups**: the viewer shows the transcript as plain styled text; no syntax colouring, no
  collapsing of long tool results, no search (⌘F is the terminal's). A background agent's `SubagentStart` has no
  file path yet, so the panel relies on the folder convention until a `SubagentStop` names the file; confirm the
  convention against a real Claude Code session (it was written from the docs, not from a transcript: the
  owner's real files were never read).

## Known limits

Driver and macOS limitations. They bound what driver scripts can do; none is a Flaude bug.

- **The driver `type` cannot produce shifted non-letter characters.** `plain_key` maps ASCII letters and digits
  only, so `!`, `_`, `~` etc. are untypeable by scripts (`key` chords with the shifted base key work around it
  per character). Uppercase letters work since task 13 (the Shift flag is now set); extend the table with the
  shifted-symbol pairs if a script ever needs them. Found while writing `header-osc-title.ui` (2026-11-24):
  "Hello from OSC" arrived as "hello from osc" until `character()` set the flag. Ordinary script text is
  unaffected — the theme scripts' `$`, `_`, `>`, `:h` typed fine because the event's characters field carries
  the glyph even without a `plain_key` code; this limit is about reliability/edge cases, not a blocker
  (2026-11-24).
- **A zsh prompt resets the terminal title to the cwd**, so an OSC title set by a command is visible only while
  that command runs. `header-osc-title.ui` asserts mid-command for that reason; a future driver command that
  captures the title at the exact prompt moment would not help — the reset is the shell's own precmd, not
  Flaude's. Found while writing the same script (2026-11-24).
- **The driver `scroll` unit is approximate.** AppKit damps phase-less precise scroll deltas (nonlinear, ~280 pt
  per 5000 `scroll` points), so scripts scroll against the limits with several swipes instead of exact
  distances. A future driver could synthesize a proper phase sequence (`began`/`changed`/`ended`) for exact
  distances. Found while writing `settings-scroll-reaches-bottom.ui` (2026-11-24); that script was retired with
  the non-scrolling Settings window, the command itself stays for future use.
- **macOS 27 removed `+[NSEvent scrollWheelEventWithType:...]`** (selector no longer resolves); the driver
  builds scroll events via `CGEventCreateScrollWheelEvent` + `eventWithCGEvent:` with the window-number stamp in
  CG integer field 51. If a future macOS removes those too, the `scroll` command needs a new construction path.
  Found while implementing the scroll command (2026-11-24).
- **Mouse driver scripts need an unlocked, frontmost session.** macOS cannot grant key status to a
  background-spawned app once the session locks (this machine locks immediately on idle), synthetic activation
  clicks need Accessibility permission, and a window that is not key delivers no mouse-tracking events — so
  `smoke-hover-close-button.ui` SKIPs (exit 77) instead of running, and hover is verified by a human in
  `docs/manual-tests/M10-settings.md` §5. The in-app fix (the main window now accepts mouse-moved events;
  SPEC 3.7.7) landed in task 12; found while fixing the "never-runnable" hover script (2026-11-24).
- **A theme FILE edit (the theme file itself, not a config file) does not trigger a reload**: the watcher
  watches Ghostty config files only, and Ghostty does not watch theme files either. Touch/edit the config to
  re-resolve. Documented in docs/manual-tests/M11.md (2026-11-24).
- **Screencapture of the terminal area renders blank** in `screencapture -l` captures (Metal layer; the task-12
  capture rig in scratchpad/task12/), so judge terminal content by driver checks, not these PNGs.
- **The leak check's hook phase needs the app's control socket**: the script re-checks it at run time and skips
  the phase (reporting it) if `tab list` fails. The id comes from `tab list --json`; M12's pin marker changed
  the text layout and had silently skipped the phase (fixed 2026-11-25; 200 hooks sent, 0 failed).

## Left on purpose

The task 15 sweep (2026-11-24) measured these and deliberately left them:

- **Clippy cognitive threshold stays at 12.** Lowering it to 10 flags 34 functions (the task's bar was <= 15).
  The cyclomatic measurement (`make complexity`, hard limit 15) is clean; the clippy cognitive gate remains the
  enforced floor. Functions clippy would flag at 10 are mostly cohesive dispatch/table code (see the cyclomatic
  list below).
- **Cyclomatic 11-13, all LEFT (cohesive single-purpose functions; splitting would scatter the logic they
  implement):** `flaude-proto/src/client.rs call` (13, error-mapping chain), `flaude-ctl/src/statusline.rs
  parse_guarded` (13, one guarded parse), `debug_input/mod.rs execute_main_expects` (13, one branch per driver
  command; M12 added the three pin/colour expects), `debug_input/script.rs tokenize_line` (12, quoting state
  machine), `activity/snapshot.rs tab_root` (12, one tree walk), `flaude-proto/src/status.rs classify` (12,
  documented hook classification), `flaude-proto/src/protocol.rs read_line_limited` (12, framing),
  `flaude-ctl/src/main.rs hooks_cmd` (12, CLI branch per hook event), `flaude/src/status.rs
  merge_matches_the_documented_precedence_for_every_combination` (11, table-driven test),
  `ghostty/callbacks.rs write_clipboard_cb` (11), `controller/actions.rs app_action` (11, action dispatch),
  `controller/ipc_handler.rs handle_request` (11, request dispatch; M12 added `tab.pin` / `tab.unpin`),
  `config_edit.rs write_atomic` (11), `flaude-proto/src/protocol.rs parse_request` (11),
  `flaude-ctl/src/install.rs apply_edit` (11).
- **Pedantic lint classes left** (573 total seen; not enabled): float `cast` precision (93), float-equality in
  layout math (90), doc backticks (58), wildcard objc2 imports (44), unused-self methods (16), struct-of-bools
  view/config structs (7).
- **Minor perf**: `ipc_handler::tab_info` builds the whole tab list to find one tab (once per `tab.new`; not
  hot). `flattened_order` is O(n^2) in tab count but only runs on user actions with < 100 tabs.

## Done

- Task 6: config live reload under symlinked parents (FSEvents canonical paths), and a static `title` in the
  user's Ghostty config no longer freezes tab titles (Flaude loads a final `title =` override; SPEC 4.3.2c/d).
- Task 19: unit-test temp-dir litter and the 0700 Ghostty layer directories (item 7), the `--run` spawned-tab
  title (item 8), the driver-SKIP label in the ui-test runner, and the Activity panel's long-title/CPU-column
  item. The tab cwd now follows the shell's `cd`: the embedded runtime never emits the `PWD` action; the
  directory is read from the foreground process on command-finished, prompt, title and activation triggers,
  before a pin, before the session is written, and before a spawned tab inherits it.
