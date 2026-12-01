# Release checklist (owner, final build)

Run this on the bundle `make app` produced, from a normal Finder session. Automated runs never
launch the release app (it would take keyboard focus), so everything below is yours.

## Before you build

- [ ] `make check` passes (fmt, clippy for debug AND release, tests, gate self-checks).
- [ ] `make ui-test`: 0 failed. The skipped list names the ten mouse scripts: run them by hand
      once (see `docs/manual-tests/ACTIVE-WINDOW.md`) and read every PASS.
- [ ] `scripts/leak-check.sh` (the full run, about 5 minutes): `leak-check: PASS`.
- [ ] `make bundle-check`: bundle checks pass and `test-bundle: ok`.

## The bundle

- [ ] `codesign -dv --verbose=2 target/Flaude.app` shows an ad-hoc signature, and
      `codesign --verify --deep --strict target/Flaude.app` is silent.
- [ ] `strings -a target/Flaude.app/Contents/MacOS/flaude | grep -c /Users/` prints `0`.
- [ ] `lipo -info` says arm64 (the only supported architecture).
- [ ] The Dock/Finder icon is the Flaude icon (a little coral fork character with two eyes, on a dark rounded square).

## First launch on a clean setup

Use a second macOS user, or move `~/.config/flaude` and `~/Library/Application Support/Flaude`
aside first (and put them back afterwards).

- [ ] Double-click `Flaude.app` in Finder: one window, one tab, a working shell in your home
      directory, the sidebar visible.
- [ ] Quarantined copy (download or AirDrop): the first launch is blocked; System Settings ▸
      Privacy & Security ▸ **Open Anyway** opens it (macOS 15+).
- [ ] ⌘, opens Settings. Settings ▸ Open config file creates `~/.config/flaude/config.toml`
      with the commented template and opens it in your editor.
- [ ] Toggle every Settings control once; the sidebar reacts live; relaunch keeps them.
- [ ] A program that asks for a permission (for example `osascript -e 'tell application
      "Finder" to get name'`) shows the macOS prompt with Flaude's wording instead of failing
      silently.

## A real agent session

- [ ] First launch with Claude Code installed: a notice says the hooks were installed, and a
      `.bak-<timestamp>` backup appears next to `~/.claude/settings.json` with your own keys
      intact; the next launch writes nothing (no second backup). `flaude-ctl doctor` in a tab
      reports every link ok. Turning off Settings ▸ Install agent hooks stops it.
- [ ] Start Claude Code in a tab: the mark is the Claude starburst, the spinner shows while it
      works, "Finished" notifies when you are in another app, needs-input badges the Dock icon.
- [ ] Ask it to run a sub-agent: the nested row with the guide line appears and goes away.
- [ ] Kill the Claude process (`kill -9`): the tab stops showing Working within a moment.

## Restore and sessions

- [ ] Open three tabs, pin one, colour one, quit with ⌘Q, relaunch: tabs, pin, colour and the
      active tab are back, with fresh shells in the saved directories.
- [ ] Start a second copy while the first runs (`open -n target/Flaude.app`): it opens a single
      fresh tab and does not touch the first copy's saved tabs.
- [ ] Drag the sidebar wider, quit, relaunch: the width is kept; change `sidebar.width` in the
      config file, relaunch: the new width wins.

## Resource use

- [ ] Idle for a minute with three tabs: Activity Monitor shows 0.0% CPU for Flaude.
- [ ] Open and close 30 tabs and Settings a few times: memory returns close to where it began.

## Uninstall

- [ ] Follow the README's Uninstall section on a throwaway copy of your Claude settings
      (`flaude-ctl uninstall-hooks claude --settings <copy>`): your own settings come back
      byte for byte.
