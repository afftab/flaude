# Agents: read this first

For any AI agent (Claude Code, Codex, OpenCode, Cursor, Command Code, GLM via prime-agent, …)
working in this repo. `SPEC.md` is the source of truth, `CLAUDE.md` holds the code rules and the
UI-test driver reference. This file is the short list of what to do and what never to touch.

## The one big rule

**The owner uses Flaude every day, from `/Applications/Flaude.app`.** You may be running inside
it. Never launch, quit, kill, replace or signal that copy, and never touch the owner's real
settings. Everything you run must be your own throwaway process.

## Do

- Work on the `dev` branch (or a branch off it). `main` stays releasable.
- Before you report done: `make check` must exit 0 (fmt, clippy debug and release, tests, gates).
- Verify UI behaviour with the input driver, not only unit tests: `scripts/ui-test.sh
  scripts/ui-tests/<name>.ui`, all of them with `make ui-test`. Add a `.ui` script for any change
  to input, focus, the sidebar or menus.
- Report skips honestly. A skipped script did **not** run. The mouse scripts skip while the owner
  is active; list them as "not run", never as passed.
- Keep temporary files in your scratchpad or `$TMPDIR`, and delete them when done.
- Wrap anything that can hang in `timeout`. Run at most one `make ui-test` or leak check at a time.
- Read the diff of what you changed before reporting. Say what you did not verify.
- Follow the code rules in `CLAUDE.md` (human-readable, one statement per line, complexity gates,
  `//!` module docs, `// SAFETY:` on unsafe).

## Do not

- Do not run `make install`, `make run`, `open target/Flaude.app` or open `/Applications/Flaude.app`.
  A test launch comes only from `scripts/ui-test.sh` or `scripts/leak-check.sh`, which use a debug
  build with throwaway HOME, state, run and config folders and never activate the app.
- Do not run `pkill`, `killall` or a broad `pgrep | kill` on `flaude` or `Flaude`. Kill only the
  exact process you started, by pid, and confirm it is yours with
  `pgrep -fl "target/(debug|release)/flaude"`.
- Do not touch the owner's real files: `~/.config/flaude/`, `~/Library/Application Support/Flaude/`,
  `~/.claude/settings.json`, `~/.config/ghostty/`. Tests that need them use `FLAUDE_CONFIG`,
  `FLAUDE_STATE_DIR`, `FLAUDE_RUN_DIR`, `FLAUDE_JOBS_DIR` and a throwaway `HOME`. If you must run
  `flaude-ctl install-hooks`, pass `--settings <a copy>` or `--dry-run`.
- Do not steal focus or activate the app. Never work around the idle gate while the owner is
  at the keyboard.
- Do not commit, push, amend, reset or rewrite history unless the task says to. Never push to
  `main`, never force-push, never commit secrets or `.env` files.
- Do not weaken a gate to make it pass: no `#[allow]` without a reason comment, no loosened
  thresholds, no deleted or `#[ignore]`d tests, no assertions that can pass vacuously.
- Do not add git features, worktrees, telemetry or network calls to the product (SPEC §1.2).
- Do not add an MCP or ACP server for orchestration; worker jobs use `flaude-ctl spawn/wait`
  (SPEC §3.19).

## Testing cheat sheet

| Goal | Command | Time |
|---|---|---|
| Everything static plus unit tests | `make check` | ~20 s |
| One UI script | `scripts/ui-test.sh scripts/ui-tests/<name>.ui` | seconds |
| All UI scripts | `make ui-test` | ~100 s |
| Leak gate, quick | `LEAK_QUICK=1 scripts/leak-check.sh` | ~3 min |
| Leak gate, release | `scripts/leak-check.sh` | ~5 min |
| Complexity report | `make complexity` | seconds |

Expected today: `make ui-test` shows 0 failed, with 10 mouse scripts skipped (they need an active
window; run them by hand per `docs/manual-tests/ACTIVE-WINDOW.md`). The test scripts clear
inherited `FLAUDE_*` variables, so running them from inside a Flaude tab is safe.

## When something fails

- Read the failure, find the cause, fix the cause. Do not retry until green.
- If a run is flaky, say so and show the repeat counts. Do not report a flake as a pass.
- If a provider or tool dies (connection errors, stalls), stop and report it. Do not claim the
  work finished.
- Anything the owner must judge by eye or run by hand goes in `docs/manual-tests/`.

## Where things are

`crates/flaude` the app · `crates/flaude-proto` protocol and status logic · `crates/flaude-ctl`
the CLI and worker jobs · `crates/ghostty-sys` libghostty bindings · `scripts/ui-tests/` driver
scripts · `docs/` BACKLOG, ORCHESTRATION, REFERENCE, manual tests.
