# M7 manual test checklist: auto-detected agents, zero setup (SPEC §3.10)

Needs a real person, a real Claude Code and (optionally) Codex. Scripted coverage (classifier,
title cleaning, precedence, coalescing, exit watcher, process reader) is in the unit tests, and a
fake-agent run is in the milestone report; this checklist is for the real programs, whose shapes
(title updates, exit timing) cannot be scripted.

Use a bundled build: `make app`, then `open -n target/Flaude.app` (add
`--env FLAUDE_STATE_DIR=/tmp/flaude-m7-state` to keep your real state untouched). Hooks are
**not** needed for section 1; if you have them installed, section 3 covers the combination.

Throughout, `CTL=/path/to/Flaude.app/Contents/MacOS/flaude-ctl` (inside a Flaude tab `$FLAUDE_CTL`
is set and `flaude-ctl` is on `PATH`). `watch -n 0.2 '$CTL tab list --json'` in another terminal
shows the title and `agent_kind` the app resolves for each tab.

## 1. Claude Code, no hooks

1. Open a tab in some directory (e.g. `~/code`). Run `claude`. Expect, within a blink (well under
   half a second): the row shows Claude's starburst mark and the subtitle is the directory path. No status dot:
   that needs hooks. The title: Claude Code's own terminal title is usually just `Claude Code`
   (with a `✳` spinner in front) or its version number (`2.1.330` on this machine, where
   `~/.local/bin/claude` is a symlink to `~/.local/share/claude/versions/2.1.330`). Both count as
   empty, so the row shows the **directory name** — never "Claude Code" and never the version
   number. If your Claude Code version does set a real task title, the row shows that instead.
2. Send a prompt (e.g. *"list the files here"*). While Claude works, watch the title: if Claude
   sets a real title the row follows it and the spinner glyph in front of it never appears in the
   row; with a static `Claude Code` / version title the row simply stays on the directory name
   (the spinner re-sends do not cause flicker or updates). The window title (⌘-tab switcher) shows
   the same text. The richer session title only comes from hooks (section 3).
3. Rename the tab (`⌘⇧R`, type `mine`): the title is `mine` and stays so while Claude keeps
   updating its title. Rename it to an empty string: Claude's title is back.
4. Exit Claude (`/exit` or Ctrl-D twice). Expect the shell's `❯` glyph and the directory name (or your
   shell's own title, if your prompt sets one) within half a second of the process exiting. Check:
   `ps -axo pid,comm,args | grep claude` shows no Claude Code process for that tab, and
   `$CTL tab list --json` has no `agent_kind` for it.
5. Run `claude` again in the same tab: Claude's mark again. Press **Ctrl-Z** to suspend it: the row goes back
   to the shell `❯` (the shell is in front). Type `fg`: Claude's mark again as soon as Claude redraws its title.
6. Start `claude` in a second tab too; close the first tab while it runs. The second tab is
   unaffected; quitting Flaude asks to confirm because a process still runs.

## 2. Codex, Gemini, and things that must not match

1. Run `codex` in a tab: Codex's knot mark. The title is Codex's own terminal title when it is more than
   the bare word `Codex` (which shows as the directory name). Exit: the shell `❯` and the
   directory name.
2. If you have `gemini` (npm `@google/gemini-cli` or Homebrew): Gemini's sparkle mark. Same for
   `opencode`, `aider`, `amp`: each shows its own mark (SPEC §3.8.2).
3. None of these change the mark (stays the shell `❯`): `vim claude.md`, `less claude.md`,
   `grep claude README.md`, a script called `claude-notes`, `node --version`,
   `python3 -m http.server`.
4. Wrappers: `sh -c 'claude'` (the shell stays in front; its argument names Claude) and a
   `#!/bin/sh` script called `claude` that runs the real one: both show Claude's mark.
   `sh -c 'grep claude README.md'` does not.
5. `claude --version` in a tab: Claude's mark flashes for the moment the binary runs, then the
   shell `❯` again.

## 3. With hooks installed

1. Run `claude` in a tab: Claude's mark immediately (detection), then the hook session title replaces the
   terminal title when the first hook event arrives; the status dot shows working.
2. Send a prompt and watch: activity subtitle (`Reading`, `Running command`, …), nested sub-agent
   rows — all as before. The mark never flips between detected and hook kinds (both say Claude).
3. Exit Claude: hooks clear first (`SessionEnd`), then the process exit clears the detection;
   the end state is the shell `❯` + directory name, no status dot.

## 4. The setting, live

1. Set `detect_agents = false` under `[sidebar]` in `~/.config/flaude/config.toml` and save.
   Within a moment, while Claude is still running: the mark drops to the shell `❯` (or stays
   Claude's if hooks report it) and the title falls back to the directory name — the title the
   agent set is forgotten. Run `claude` in a fresh tab: no agent mark, directory name.
2. Remove the line (or set `true`) and save: running agents are picked up within a moment, new
   ones as before.

## 5. Light theme

Switch to a light Ghostty theme (`FLAUDE_GHOSTTY_EXTRA_CONFIG` or your config). The marks are
the same monochrome drawings in the light palette (SPEC §3.8.2); the gutter alignment of all
rows is identical to the dark theme.
