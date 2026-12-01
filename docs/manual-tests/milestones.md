# Milestone manual checks (owner)

One section per milestone, in order. Release-time checks are in `RELEASE.md`; the ten mouse scripts are in `ACTIVE-WINDOW.md`.


---

## M3 manual test checklist: input completeness

Synthetic input is blocked on the dev machine, so these steps are for a human. Run a normal build
(`cargo run -p flaude`, or `make run`); use a throwaway directory such as `/tmp/m3`.
Each step lists the action and the expected result.

Prerequisites: a Ghostty config with default `clipboard-*` settings, an installed Japanese input
source (Hiragana), the US International keyboard (for dead keys), `vim`, `htop`, and `claude`.

### 1. Clipboard

1. Type `echo hello world`, select the text with the mouse, press **⌘C**, then **⌘V** at the prompt.
   Expect: `echo hello world` is pasted. The Edit menu shows Copy greyed out when nothing is selected.
2. Press **⌘A** at the prompt. Expect: the screen contents are selected; **⌘C** copies them.
3. Run `seq 1 200 | pbcopy`, start `claude`, press **⌘V** at its prompt.
   Expect: all 200 lines arrive as one bracketed paste (no line is submitted early), and Claude Code
   shows the paste as a block or placeholder.
4. In a plain `zsh` prompt paste text that contains a newline and `rm -rf /tmp/m3-nothing`.
   Expect: with the default `clipboard-paste-protection` Ghostty asks "potentially unsafe paste"
   unless bracketed paste is active. Cancel keeps the text out; Paste inserts it.
5. OSC 52 write: `printf '\e]52;c;%s\a' "$(printf flaude | base64)"`. Expect: `pbpaste` prints `flaude`
   (an alert appears first only if `clipboard-write = ask`).
6. OSC 52 read: `printf '\e]52;c;?\a'`. Expect: an "Authorize clipboard read" alert (default `ask`);
   Cancel denies, Allow returns the clipboard to the program.

### 2. Mouse

1. Drag across text: a selection follows the pointer; double-click selects a word, triple-click a line.
2. Scroll with a trackpad in `seq 1 500`: smooth, with momentum after lifting the fingers. Scroll with a
   mouse wheel: line steps.
3. `vim /tmp/m3/a.txt`, then `:set mouse=a`. Click moves the cursor, drag selects (visual mode),
   scroll wheel scrolls the buffer.
4. `htop`: click a column header to sort, click a process row, scroll the list.
5. Right-click on plain shell output: a menu with Copy, Paste, Select All, Clear Screen appears; Copy is
   greyed when nothing is selected. Inside `vim` with `mouse=a` right-click goes to vim and no menu shows.
6. Hover a URL (`echo https://example.com`) while holding **⌘**: the URL preview pill appears at the
   bottom-left of the terminal, the pointer becomes a hand, and **⌘-click** opens the browser.
7. Hide-on-typing / pointer shapes: over text the I-beam shows; in `vim` with a mouse program the shape
   follows what the program requests.
8. Force click (trackpad with Force Touch, "Force Click and haptic feedback" enabled) on a word:
   the macOS look-up popover appears at the word.

### 3. File drag and drop

1. Drag a file from Finder onto the terminal. Expect: its path is typed at the cursor, shell-escaped
   (create `/tmp/m3/my file (1).txt` to see the backslashes), not executed.
2. Drag two files: both paths, separated by a space.
3. Drag selected text from another app onto the terminal: the text is typed.

### 4. IME (Japanese)

1. Switch to Hiragana, type `nihongo`. Expect: underlined composition "にほんご" inline at the cursor.
2. Press Space: the candidate window opens directly under the cursor (not at the window corner) and
   follows the cursor when the line wraps or the window is resized. Enter commits.
3. While composing press **Esc**: composition cancels, nothing is sent to the shell.
4. While composing press **Backspace** until empty: nothing extra is deleted from the prompt.
5. Commit text, then press an arrow key: the cursor moves (the key is not swallowed).
6. In `vim` insert mode, repeat 1–2: composition works and committed text lands in the buffer.
7. Switch input sources with **⌃Space** while at the prompt: no stray characters appear in the terminal.

### 5. Dead keys and emoji

1. US International keyboard: type `'` then `e`. Expect `é`. Type `'` then Space: `'`. Type `"` then `u`: `ü`.
2. Option layouts: **⌥e** then `e` gives `é` with `macos-option-as-alt = false`; with
   `macos-option-as-alt = true` **⌥b** / **⌥f** move by word at the prompt.
3. **⌃⌘Space** opens the emoji picker; choosing an emoji inserts it at the cursor.
4. **⌃C** interrupts `sleep 100`; **⇧Enter** reaches `claude` as a newline.

### 6. Find

1. Run `seq 1 300`, press **⌘F**. Expect: a pill appears top-right of the terminal with a focused
   field; the pill uses the terminal font and the sidebar's colours (no accent colour).
2. Type `42`. After a short pause matches highlight and the counter shows `n/total`.
3. **Return** or **⌘G** goes to the next match; **⇧Return** or **⌘⇧G** to the previous; the chevron
   buttons do the same; the counter updates.
4. **Esc** (or the × button) closes the pill, clears the highlights and returns focus to the terminal.
5. Open find in tab A, switch to tab B: no pill. Switch back: the pill and query are restored.
6. **⌘F** while the pill is open focuses its field instead of opening a second one.

### 7. Secure input

1. Run `sudo -k; sudo true`. While the password prompt is up, `ioreg -l -w 0 | grep SecureInput`
   (or the menu-bar lock indicator in Terminal-style apps) shows secure input owned by Flaude.
2. After the prompt ends the indicator disappears. Switching to another app while at the prompt
   releases secure input; coming back re-applies it. Quitting Flaude never leaves it enabled.

### Known limits

- The look-up popover (force click) shows plain text without the terminal font.
- Find does not search other tabs; each tab keeps its own query.


---

## M4 manual test checklist: persistence, config, polish

These are the checks that need a real person (permission prompts, clicks, Dock, system appearance).
Everything else (state round trip, restore, config parsing, bundle layout, `TERM`) is covered by unit
tests and the scripted runs listed in the milestone report.

Use a bundled build for the notification and Dock checks: `make app && open target/Flaude.app`
(notifications are disabled when running unbundled with `cargo run`).
To avoid touching your real state while testing, launch with a scratch state directory:
`open -n target/Flaude.app --env FLAUDE_STATE_DIR=/tmp/flaude-m4-state`.

### 1. Quit confirmation and close behaviour

1. Open two tabs. In one run `sleep 1000`. Press **⌘W** on that tab.
   Expect: "Close this tab?" with Close / Cancel. Cancel keeps it; Close terminates the sleep.
2. With `sleep 1000` still running in a tab press **⌘Q**. Expect: "Quit Flaude?" Cancel keeps the app.
3. Same for **⌘⇧W** (close window). Expect: "Close window?".
4. At an idle prompt (nothing running) **⌘W** closes without asking (shell integration reports a prompt).
5. Set `confirm_close_busy = false` in `~/.config/flaude/config.toml`: steps 1–3 close without asking.
6. Close the last tab. Expect: a fresh tab opens (default `close_last_tab = "new_tab"`). With
   `close_last_tab = "close_window"` the window closes and the app quits.

### 2. State restore

1. Open 4 tabs in different directories (`cd /usr`, `cd /var`, …); rename one with **⌘⇧R**; select the 3rd
   tab; resize the window and drag the sidebar divider wider; **⌘B** to collapse the sidebar.
2. Quit with **⌘Q**, relaunch. Expect: 4 tabs with the same titles/directories/order, the 3rd selected,
   the same window frame, the same sidebar width, and the sidebar still collapsed.
3. Quit, delete one of the saved directories, relaunch: that tab starts in `$HOME`.
4. Quit, corrupt `~/Library/Application Support/Flaude/state.json` (e.g. `echo '{' > state.json`),
   relaunch: Flaude starts with one tab, shows a notice, and `state.json.bak-<timestamp>` exists.
5. Move the window to a second display, quit, disconnect the display, relaunch: the window appears on
   the remaining screen (the saved frame is ignored when it is off-screen).
6. With `restore_tabs = false` the window frame is still restored but only one fresh tab opens.

### 3. Config live reload

1. Run Flaude with a Ghostty config containing `font-size = 14`. Edit `~/.config/ghostty/config`, change it
   to `font-size = 20`, save. Expect: the terminals re-render with the new size within about a second,
   without restarting, and the first terminal line stays aligned with the first tab row.
2. Change `theme = ...` (or `background`/`foreground`): the sidebar, window and pills recolour live.
3. Edit `~/.config/flaude/config.toml`: set `[sidebar] compact = true`. Rows shrink to one line (28 pt).
   Set `show_cwd = false` for the same effect without compact. Set `vibrancy = true`: the sidebar gets
   a translucent background; `false` returns to the flat surface.
4. Change `[keybinds] new_tab = "cmd+n"`: the Shell menu now shows ⌘N for New Tab; ⌘T no longer works.
5. Put invalid TOML (`[general` ) in config.toml. Expect: a pill at the top of the terminal column
   ("config.toml: …"), defaults in effect, and it disappears after about 8 seconds. Fix the file: it recovers.
6. Atomic-save editors (vim, VS Code) must trigger reloads as well as plain `echo >>`.

### 4. Appearance switching

1. Use a Ghostty theme with both variants, e.g. `theme = light:Catppuccin Latte,dark:Catppuccin Mocha`.
2. Toggle System Settings > Appearance between Light and Dark. Expect: terminal colours switch, the
   sidebar/window/pills follow, the title bar buttons and menus change appearance to match.

### 5. Desktop notifications (bundled build only)

1. In tab A run `sleep 3; printf '\e]9;Build finished\a'`, then immediately switch to tab B.
   Expect: the macOS permission prompt appears the first time ("Flaude would like to send notifications");
   allow it. A notification "Build finished" appears and the Dock icon gets a badge once a tab needs input.
2. Click the notification. Expect: Flaude comes to the front and tab A is selected; the notification is removed.
3. OSC 777: `printf '\e]777;notify;Title;Body text\a'` shows a notification titled "Title".
4. With the app frontmost and the tab visible no notification is posted.
5. `[notifications] enabled = false` suppresses them; `sound = true` plays the default sound.
6. Dock badge: the number of tabs in the "needs input" state (orange/yellow dot). Selecting such a tab does
   not clear the dot by itself; it clears when the program continues.
7. Unbundled (`cargo run`): no prompt, no crash; the log says notifications are disabled.

### 6. Packaging

1. `make app` builds `target/Flaude.app`; it has the minimal prompt-chevron icon in Finder and the Dock.
2. Double-click it in Finder (first launch may need right-click > Open since it is ad-hoc signed).
3. In a tab run `echo $TERM $TERMINFO`. Expect `xterm-ghostty` and a path inside the app bundle's `Resources/terminfo`.
4. `which flaude-ctl` is not on PATH yet (M5), but `ls Flaude.app/Contents/MacOS` lists `flaude` and `flaude-ctl`.


---

## M5 manual test checklist: agent status via hooks

Needs a real person and a real Claude Code. Scripted coverage (socket, env, status transitions,
screenshots) is in the milestone report. Use a bundled build: `make app`, then
`open -n target/Flaude.app` (add `--env FLAUDE_STATE_DIR=/tmp/flaude-m5-state` to keep your real
state untouched). Unbundled runs have no desktop notifications.

Throughout, `CTL=/path/to/Flaude.app/Contents/MacOS/flaude-ctl` (inside a Flaude tab `$FLAUDE_CTL`
is already set and `flaude-ctl` is on `PATH`).

### 1. Install hooks into a COPY first

1. `cp ~/.claude/settings.json /tmp/claude-settings-copy.json` (create `{}` if you have none).
2. `$CTL install-hooks claude --settings /tmp/claude-settings-copy.json --dry-run` shows a diff; the
   file is unchanged.
3. `$CTL install-hooks claude --settings /tmp/claude-settings-copy.json` then inspect the copy: Flaude
   entries added, your existing hooks untouched. Run it again: no duplicates (`nothing to install`).
   Expect entries for exactly these 12 events: `SessionStart`, `UserPromptSubmit`, `PreToolUse`,
   `PostToolUse`, `PostToolUseFailure`, `Notification`, `PermissionRequest`, `Stop`, `StopFailure`,
   `SubagentStart`, `SubagentStop`, `SessionEnd`. If your real settings predate sub-agents, re-running
   the install adds `SubagentStart` / `SubagentStop` (see `M6-subagents.md`).
4. Only when happy, run `$CTL install-hooks claude` for the real file.

### 2. Set Up Agent Status… menu item

1. Flaude menu → **Set Up Agent Status…**. Expect an alert listing the `--dry-run`, install and
   uninstall commands for claude and codex, plus the three status-line bridge commands
   (`install-statusline --dry-run`, `install-statusline`, `uninstall-statusline`), using the real path
   of `flaude-ctl`.
2. **Copy Commands** puts the same text on the clipboard. Nothing is installed by the alert itself
   (check `~/.claude/settings.json` is unchanged).

### 3. Real Claude Code

Open 3 tabs; start `claude` in tab 2 and 3.

1. Submit a prompt in tab 2, then switch to tab 1. Expect a working ring on tab 2.
2. When Claude finishes, expect the ring to become a green dot about 1.5 s after the last tool
   call (no flicker between tool calls) and, if Flaude is not the frontmost app or tab 2 is not
   visible, a "Finished" notification. Exception: if Claude left background work running, the tab
   stays on the ring with `Background: …` instead (M8 §3).
3. Ask for something that needs permission (e.g. `run ls`). Expect a yellow dot on tab 3, a
   notification "Waiting for your input", and the Dock badge showing 1.
4. Click the notification: tab 3 activates. Answer the prompt: yellow clears when Claude continues.
5. Select tab 2: the green dot clears. A tab that finishes while it is selected never shows green.

### 4. ⌘J jump to next needing input

1. With two tabs showing yellow, press **⌘J** repeatedly: it cycles through them in tab order,
   wrapping around, skipping the current tab.
2. With none needing input: system beep, selection unchanged.
3. Window menu shows "Jump to Next Needing Input ⌘J"; rebind with `jump_needs_input` in `[keybinds]`.

### 5. Control CLI

`$CTL tab list --json`, `$CTL tab new --cwd /tmp --title x`, `$CTL tab rename <id> y`,
`$CTL tab focus <id>`, `$CTL tab rename 00000000-0000-0000-0000-000000000000 z` (error `not_found`).

### 6. Silent outside Flaude

In another terminal app: `echo '{}' | $CTL hook claude Stop; echo $?` prints nothing and exits 0.
Also with Flaude not running.

### 7. Uninstall

`$CTL uninstall-hooks claude --dry-run`, then without `--dry-run`: Flaude entries removed, your own
hooks intact.

### 8. Socket hygiene

1. `ls -l ~/Library/Application\ Support/Flaude/run`: directory `drwx------`, socket `srw-------`.
2. Quit Flaude normally: the socket file is gone. Force-quit (`kill -9`), relaunch: the stale
   socket of the dead process is removed.


---

## M6 manual test checklist: sub-agents nested in the sidebar (SPEC §3.9)

Needs a real person, a real Claude Code (and optionally Codex). Scripted coverage (reducer, layout,
truncation, click mapping) is in the unit tests; this checklist is for the real hook stream.

Use a bundled build: `make app`, then `open -n target/Flaude.app`. Throughout,
`CTL=/path/to/Flaude.app/Contents/MacOS/flaude-ctl` (inside a Flaude tab `$FLAUDE_CTL` is set and
`flaude-ctl` is on `PATH`).

### 1. Hooks: re-run `install-hooks` (dry-run first, real run second)

The sub-agent rows need the `SubagentStart` and `SubagentStop` events, which existing installs do not
have yet.

1. `$CTL install-hooks claude --dry-run` — read the diff. On an existing install it should show only
   the two new groups (`SubagentStart`, `SubagentStop`); on a fresh file, all 12 events.
2. Practise on a copy if you like: `cp ~/.claude/settings.json /tmp/claude-settings-copy.json` and
   `$CTL install-hooks claude --settings /tmp/claude-settings-copy.json --dry-run`, then without
   `--dry-run`.
3. `$CTL install-hooks claude` for the real file (a `.bak-<timestamp>` backup is written next to it).
4. Check: `python3 -c "import json;print(sorted(json.load(open('~/.claude/settings.json'))['hooks']))"`
   lists `SubagentStart` and `SubagentStop`. Each is one `flaude-ctl hook claude <Event>` line guarded
   by `[ -n "$FLAUDE_CTL" ]`, with no matcher (so every agent type is reported).
5. Codex, if you use it: `$CTL install-hooks codex --dry-run`, then `$CTL install-hooks codex`; Codex
   asks you to trust the hooks (`/hooks` inside Codex).

### 2. See the rows

1. Open a Flaude tab, run `claude`, and give it a task that names two sub-agents, e.g.
   `Use the Explore agent to find where the config loader is defined, and the Plan agent to outline a
   change that adds a new setting.`
2. While they run, expect under the tab (not in any other tab):
   - a thin vertical guide from the tab's glyph down past the nested rows, with an elbow into each row;
   - one row per sub-agent: the tab's agent mark in a faint tone, then `Explore · Searching`,
     `Plan · Reading` (type, then activity from the last tool; `Thinking` before the first tool), and a
     spinning ring at the right edge, on the same vertical axis as every other row;
   - the tab's own row keeps its title and its activity (`Delegating` or the last parent tool).
3. Hover a nested row: a hover pill appears; the tab's row does not change. Click the nested row: the
   tab becomes the active tab (terminal focus moves to it); nothing else happens, no new tab appears
   (`$CTL tab list --json` still lists only real tabs).
4. When a sub-agent finishes: its ring becomes a green dot and the row disappears about 3 s later
   (watch for it). When Claude's whole turn ends (`Stop`) with nothing left in the background, all
   remaining rows go at once. If the `Stop` still lists running sub-agents (`background_tasks`, e.g. a
   background `Task`), the tab stays Working with `Background: subagent` and exactly those rows stay
   (M8 §3).
5. Long labels: ask for a sub-agent with a long type (`general-purpose`) that runs a tool
   (`Edit`). The row must read `general-purpose…` (one string, tail-truncated with an ellipsis) —
   never `general-purpose ·` with nothing after the separator.
6. Overflow: ask for at least six sub-agents at once (`Use six Explore agents in parallel: ...`). Expect
   3 nested rows plus a faint `+N more` row (e.g. `+3 more`). As they finish, hidden rows appear and
   the count drops; the `+N more` row disappears when 4 or fewer are still running.
7. Light theme: switch to a light Ghostty theme (`FLAUDE_GHOSTTY_EXTRA_CONFIG` or your config). Same
   geometry; the guide and rows are simply drawn in the light palette.

### 3. Esc / interrupt, closing, hiding

1. Press **Esc** in Claude Code while sub-agents run. Claude Code has no interrupt event; a
   `PostToolUseFailure` with `is_interrupt: true` (if one fires) clears the tab and its rows at once,
   otherwise the rows clear when Claude reports `SubagentStop` for the cancelled sub-agents, at the
   latest on the next `Stop` or `SessionEnd`. Note how long they linger and write the observation into
   the table in M8 §4. In Codex the `Interrupt` hook clears them immediately.
2. Close the tab (or quit Claude Code) while sub-agents run: the rows vanish with the tab.
3. Hide them: set `show_subagents = false` under `[sidebar]` in `~/.config/flaude/config.toml` and
   save — Flaude reloads its config live. Nested rows and the guide are gone; the tab's own status dot
   still follows the agent. Set it back to `true` (the default) to bring them back.
4. Restart Flaude with the tabs restored: no nested rows on restored tabs, even if agents are still
   running (they reappear on the next hook event).

### 4. Uninstall

`$CTL uninstall-hooks claude --dry-run` to preview, then `$CTL uninstall-hooks claude`: all Flaude
entries (including `SubagentStart` / `SubagentStop`) are removed, your own hooks stay. Codex:
`$CTL uninstall-hooks codex`.


---

## M7 manual test checklist: auto-detected agents, zero setup (SPEC §3.10)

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

### 1. Claude Code, no hooks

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

### 2. Codex, Gemini, and things that must not match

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

### 3. With hooks installed

1. Run `claude` in a tab: Claude's mark immediately (detection), then the hook session title replaces the
   terminal title when the first hook event arrives; the status dot shows working.
2. Send a prompt and watch: activity subtitle (`Reading`, `Running command`, …), nested sub-agent
   rows — all as before. The mark never flips between detected and hook kinds (both say Claude).
3. Exit Claude: hooks clear first (`SessionEnd`), then the process exit clears the detection;
   the end state is the shell `❯` + directory name, no status dot.

### 4. The setting, live

1. Set `detect_agents = false` under `[sidebar]` in `~/.config/flaude/config.toml` and save.
   Within a moment, while Claude is still running: the mark drops to the shell `❯` (or stays
   Claude's if hooks report it) and the title falls back to the directory name — the title the
   agent set is forgotten. Run `claude` in a fresh tab: no agent mark, directory name.
2. Remove the line (or set `true`) and save: running agents are picked up within a moment, new
   ones as before.

### 5. Light theme

Switch to a light Ghostty theme (`FLAUDE_GHOSTTY_EXTRA_CONFIG` or your config). The marks are
the same monochrome drawings in the light palette (SPEC §3.8.2); the gutter alignment of all
rows is identical to the dark theme.


---

## M8 manual test checklist: session titles from the status line, background-aware status (SPEC §3.11, §3.12, §3.13)

Needs a real person and a real Claude Code. Scripted coverage (bridge chaining, installer, reducer,
handler rule, title hint) is in the unit tests and a fake-input end-to-end run is in the task report;
this checklist is for the real hook and status-line streams, whose shapes cannot be scripted.

Use a bundled build: `make app`, then `open -n target/Flaude.app` (add `--env FLAUDE_STATE_DIR=/tmp/flaude-m8-state`
to keep your real state untouched). Sections 1–3 build on the hooks of M5 (`$CTL install-hooks claude`);
section 5 works without hooks.

Throughout, `CTL=/path/to/Flaude.app/Contents/MacOS/flaude-ctl` (inside a Flaude tab `$FLAUDE_CTL` is set and
`flaude-ctl` is on `PATH`). `watch -n 0.2 '$CTL tab list --json'` in another terminal shows each tab's
`title` and `status` as the app resolves them.

### 1. Install the status-line bridge on a COPY first

1. `cp ~/.claude/settings.json /tmp/claude-settings-copy.json` (write `{}` into the copy if you have no
   settings file). Keep a second copy for the byte comparison: `cp ~/.claude/settings.json /tmp/claude-settings-orig.json`.
2. `$CTL install-statusline --settings /tmp/claude-settings-copy.json --dry-run` — read the diff. Expect
   only the `statusLine` field to change: none → `"command": "<ctl path> statusline"`; an existing
   `"type": "command"` → `"command": "<ctl path> statusline --chain-b64 <base64>"` with your original
   command inside the base64, and `padding` / `refreshInterval` untouched. The file itself is unchanged.
3. Decode and check the wrapped command: `python3 -c "import json,base64;print(base64.b64decode(json.load(open('/tmp/claude-settings-copy.json'))['statusLine']['command'].split('--chain-b64 ')[1]).decode())"`
   — it must print your original command exactly.
4. `$CTL install-statusline --settings /tmp/claude-settings-copy.json` — a `settings.json.bak-<timestamp>`
   appears next to the copy with the original bytes. Run it again: `nothing to install (already installed)`.
5. `$CTL uninstall-statusline --settings /tmp/claude-settings-copy.json`, then `diff /tmp/claude-settings-orig.json /tmp/claude-settings-copy.json`.
   The JSON content and your original command are identical. (A file you wrote in another style — tabs,
   4-space indent — is re-rendered in the standard 2-space style; the `.bak` file keeps the exact bytes.)
6. If you have no `statusLine` at all, also try a throw-away file with one of another type, e.g.
   `echo '{"statusLine":{"type":"static","text":"hi"}}' > /tmp/sl.json`: install must refuse with a message
   naming `"command"` and leave the file untouched; `echo '{ nope' > /tmp/sl.json` is refused as invalid JSON.
7. Only when happy, for the real file: `$CTL install-statusline --dry-run`, read the diff, then
   `$CTL install-statusline`.

Caveat: a project-level `.claude/settings.json` with its own `statusLine` overrides the user-level one, so
the bridge only applies in projects without their own `statusLine` (or with the bridge installed there too).
Run this checklist in a directory without a project settings file.

### 2. The title arrives

Open a tab in some directory (e.g. `~/code`). Start `claude`.

1. Before any prompt: the tab title is the directory name (Claude's default display name such as
   `my-app-3f` does not count as a session title). If your shell shows a status line of your own, it
   renders exactly as before the bridge (compare with the bridge uninstalled if in doubt).
2. Send a prompt (e.g. *"list the files here"*). Once Claude has generated a session title (usually after
   the first response), the tab title becomes that title, e.g. `List project files`. Check `$CTL tab list --json`:
   the same text, and `agent_kind` `claude` even without hooks (the bridge marks the tab).
3. Inside Claude, `/rename Auth refactor`. Within about a second the tab title is `Auth refactor`.
4. In Flaude, rename the tab (`⌘⇧R`, type `mine`): the title is `mine` and stays so while Claude keeps
   updating its title. Rename to an empty string: `Auth refactor` is back.
5. Type something in the terminal (do not press Enter), e.g. `secret draft text`. It must not appear in the
   tab title, subtitle, or `$CTL tab list --json` — only the three typed fields (`session_id`, `session_name`,
   model name) ever reach the app.
6. `/exit`, then start `claude --resume` and pick the session: the tab shows the session title again (the
   status line runs at session start).

If the title never arrives: check the status line shows at all (your command still runs?),
`FLAUDE_DEBUG=1` in the tab before starting Claude makes `flaude-ctl` print errors to stderr, and
`$CTL ping` must print `pong` from inside the tab.

### 3. Background work keeps the tab Working (hooks required)

Practise section 1 of M6 first if your hooks predate sub-agents. In the `claude` tab:

1. Ask for a sub-agent that runs in the background, e.g. *"Start an Explore agent in the background that
   sleeps for a minute, then tell me you started it"* (Claude Code's background `Task`/`Agent` runs; use
   whatever your version offers). While the parent is done but the sub-agent runs, expect: the tab's ring
   keeps spinning (no green dot), the subtitle reads `Background: subagent`, and the sub-agent row stays
   under the tab. `$CTL tab list --json` shows `working`. (A plain background shell task instead —
   *"run `sleep 90` in the background"* — gives `Background: shell` and no child row.)
2. Switch to another tab while it waits: still `working` (no "Finished" notification while background
   work runs).
3. When the background sub-agent finishes and the parent's final `Stop` arrives with an empty list: the
   tab becomes Done (green dot if the tab is not the active one, Idle otherwise) and the child row goes.
4. A prompt answered with no background work behaves as before (M5 §3.2): Done/Idle about 1.5 s after
   the last tool call.

Record the raw events if anything differs: with hooks installed, the reducer input is what `flaude-ctl hook`
received; `FLAUDE_DEBUG=1` is not enough to see payloads (by design). Note the Claude Code version.

### 4. Esc during work — WRITE DOWN what you observe

The hook sequence on interrupt is unconfirmed (SPEC §3.12.4). Do both, and note for each: the tab's dot
and subtitle over time, when sub-agent rows disappear, `$CTL tab list --json` before/after, and the
Claude Code version.

| Scenario | Dot/subtitle right after Esc | 2 s later | After the next prompt | Notes |
|---|---|---|---|---|
| Esc while Claude is thinking (no tool) | | | | |
| Esc while a tool runs (e.g. a `sleep 20` Bash command) | | | | |
| Esc while sub-agents run | | | | |

What the code does today: a `PostToolUseFailure` with `is_interrupt: true` is treated as an interrupt
(Idle at once, sub-agent rows cleared); Claude fires no `Stop` after a user interrupt; cancelled
sub-agents are expected to report `SubagentStop`, which clears their rows. Expected: the ring goes away
promptly after Esc and the tab shows no status until the next prompt. If the ring stays on until the
next prompt, write down which events arrived (Claude Code's `--debug` logs show hook firings).

### 5. Title-spinner calibration (`sidebar.title_status`, no hooks needed)

Works with or without hooks; hooks always win, so to see the title hint alone, uninstall the hooks for
this section or use a Claude tab with no hook session.

1. Launch Flaude with the calibration log: `open -n target/Flaude.app --env FLAUDE_LOG_TITLES=/tmp/flaude-titles.log`
   (or export the variable in the shell that runs `cargo run` / the binary directly). The file is
   created on the first title report.
2. Set `title_status = true` under `[sidebar]` in `~/.config/flaude/config.toml` and save (Flaude reloads
   live).
3. In a Flaude tab, start `claude` and send a prompt that takes a while with tools (e.g. *"read every
   file under src and summarise"*). Expect while it works: the tab's ring and the subtitle `Thinking`;
   when it waits for you: the ring goes away. Note what the title itself looks like (`⠋ …` spinner?).
4. Send a prompt, press Esc, note whether the ring stops at once.
5. Set `title_status = false` again: no ring from the title any more (only hook data or nothing).
6. Send back `/tmp/flaude-titles.log` (or `head -200` of it, plus the lines around a working phase).
   It contains one line per title report — `timestamp<TAB>tab_id<TAB>escaped title` — and nothing else.
   The rule will be checked against it: braille first character = working, `✳` or no glyph = idle.

### 6. Uninstall everything

```sh
$CTL uninstall-statusline --dry-run   # preview
$CTL uninstall-statusline             # your original statusLine command back (or the field removed)
$CTL uninstall-hooks claude --dry-run
$CTL uninstall-hooks claude
```

Check: `cat ~/.claude/settings.json` has no `statusLine` with `flaude-ctl` and no `FLAUDE_CTL` entries;
the `.bak-*` files next to it can be deleted. Set `title_status = false` (or remove the line) and unset
`FLAUDE_LOG_TITLES`; delete `/tmp/flaude-titles.log`.


---

## M9 — Tabs that agents open themselves

Everything here runs against your normal Flaude app. No fake inputs needed for the happy path;
`flaude-ctl` is the same binary the agents use.

### 1. Spawn a tab from inside a tab

1. Open Flaude, note the first tab (call it A). Run in A:
   ```sh
   flaude-ctl tab new --run "echo hi; sleep 30"
   ```
2. Expect: a new 40 pt row **nested under A**, with the guide line and an elbow into the row's
   first line; selecting it shows `hi` followed by the running `sleep`.
3. Check the cwd was inherited: the spawned tab's title/path shows A's working directory
   (`flaude-ctl tab list` prints it; the reply of `tab new` is the new tab id).
4. `flaude-ctl tab list --json`: the new tab has `"parent_id": "<A's id>"`, and A does not.

### 2. A real agent spawning a helper tab

1. In tab A start a real agent (Claude Code) and ask it: "open a helper tab running
   `sleep 60` using flaude-ctl, then continue".
2. Expect: the helper appears nested under A exactly like above, with the same guide; the
   agent tab keeps its own mark/title/status and nothing rolls up to A.

### 3. Closing the parent promotes the children

1. With A having one or two spawned tabs, close A (⌘W or the row's ×).
2. Expect: the spawned tabs become top-level rows at A's former position, in their existing
   order; the guide disappears; their terminals keep running.

### 4. Detach from Parent

1. Right-click a spawned tab's row.
2. Expect: **Detach from Parent** is enabled (greyed out on top-level rows). Choose it: the
   tab becomes a top-level row placed right after its former parent.

### 5. ⌘1–⌘9 order

1. With tabs `[A, A's child, B]`, hold ⌘ to show the number hints: A=1, the child=2, B=3.
2. ⌘2 selects the spawned tab; ⌃Tab cycles A → child → B.

### 6. Quit and relaunch restore

1. Quit Flaude (⌘Q) with a nested pair; relaunch.
2. Expect: the pair is nested again (the guide returns). A state file whose parent tab was not
   restored (e.g. hand-edited) restores the child at top level.

### 7. Drag among siblings

1. Give A two spawned tabs; drag the second above the first: allowed.
2. Try to drag a spawned tab below the last root: not allowed (no drop).
3. Drag a root tab above another root: the whole group (root + children) moves.

### 8. Refusals

```sh
flaude-ctl tab new --run "$(python3 -c 'print("x"*5000)')"   # refused: over 4 KiB
flaude-ctl tab new --run "$(printf 'echo\rhi')"              # refused: control character
```

Both fail before contacting the app with a clear error; the app refuses the same input sent
raw to the socket.


---

## M10 — Renaming a tab

The automated regression scripts (`scripts/ui-tests/rename-*.ui`, `make ui-test`) already drive
every entry point with real events. This checklist is for a human sanity pass against your
normal app — mostly things a script cannot feel (cursor, selection, immediate feel).

### 1. The three entry points open the inline editor

1. **⌘⇧R** with any tab active.
2. **Double-click** on the tab's title text (not the whole row: a single click selects).
3. Right-click the row → **Rename** (or the Shell ▸ **Rename Tab** menu item).

Expect each time: the row's title becomes an inline text field with the current title selected,
the caret in it, and the sidebar stays put (no relayout beyond the field). ⌘⇧R also reveals the
sidebar first when it is collapsed.

### 2. Commit and cancel

1. Type a new name, press **Return**: the row shows the new name; focus returns to the terminal
   (type and see it reach the shell).
2. Open the editor again, edit, press **Esc**: the old name stays, focus back on the terminal.
3. Open the editor, click elsewhere in the window (e.g. the terminal): commits, not cancels.
4. Open the editor, clear all text, commit: the custom title is gone — the row falls back to the
   agent/terminal/directory title it had before the rename.
5. Whitespace-only input counts as empty (trimmed).

### 3. While editing

- Typing, arrows, Home/End, and ⌘A behave like a normal text field; the terminal must not
  receive any keystroke while the field is open.
- The editor must not close by itself right after opening (that was the original bug: the title
  flashed and reverted).
- Switching tabs with ⌘1/⌘2 while editing commits the rename first.

### 4. It sticks

- A rename survives tab switching, ⌘W of other tabs, hide/show of the sidebar (⌘B), and
  quit/relaunch (with `restore_tabs = true`).
- `flaude-ctl tab list --json` shows the custom title for the renamed tab.
- An agent starting or exiting later in that tab does not clobber the rename (a rename wins over
  agent and terminal titles).


---

## M10 — Settings window (SPEC §3.14)

The automated scripts (`scripts/ui-tests/settings-*.ui`, `make ui-test`) already drive every
control, the config writes, and the theme resolution. This checklist is for a human pass on
things a script cannot feel — plus one assertion that needs a real frontmost app (hover
unrelated, see the Settings section above, step 5) and an unlocked session.

### 1. Opening and closing

1. **⌘,** opens the window (Flaude ▸ Settings… too); the sidebar gear and its right-click menu
   also open it. A second ⌘, while open just brings it to front — never a second window.
2. **Esc** and **⌘W** close the window; the app keeps running (no window close quits the app).
3. The window is 520 pt wide and its height comes from the content: the four groups and nine
   rows of §3.14.2 fit without scrolling, so there is no scroll view and no "Activity" section
   (the Activity panel is ⌘⌥M or the gear menu, §3.15.1).

### 2. Appearance

1. **Mode System**: the app follows macOS light/dark.
2. **Mode Light / Mode Dark**: the whole app (sidebar, terminal background, Settings window)
   switches at once — the terminal background must follow the `light:`/`dark:` theme of the
   Ghostty `theme = light:X,dark:Y` pair too.
3. The two theme pop-ups (**Light theme**, **Dark theme**) are always shown, filled from the
   bundled Ghostty themes and your own theme catalogue, and show the theme each side currently
   resolves to. Pick a light and a dark theme (e.g. Catppuccin Latte / Catppuccin Mocha): the
   tokens and terminal background follow each mode change live, and your Ghostty config file
   is never edited (only `light_theme` / `dark_theme` in `config.toml`).
4. There is no "Custom themes" switch (removed in M11); the pop-ups are the whole control.
5. With your own `theme = light:…,dark:…` and neither pop-up set, flipping Light/Dark must
   still switch the terminal theme (this was the M10 dark-mode bug).

### 3. Everything writes immediately (no Apply button)

1. Flip any switch or pop-up and check the value landed in `~/.config/flaude/config.toml`
   while the window is still open — with any TOML comments around it intact.
2. The comment-preserving writer keeps unknown keys and comments; a broken `config.toml`
   disables the controls and shows the parse error (fix the file, controls re-enable).
   (Sidebar width is config-only since M11; there is no stepper in the window.)

### 4. Files

1. **Open config file** opens it in your editor.
2. **Set Up Agent Status…** explains the opt-in Claude hook install — it must not install
   anything. There is no Codex installer and no Activity button in this window.

### 5. Feel (real app, frontmost)

1. Switch controls show a clearly tinted ON state (system accent colour). Note: in
   screenshots taken of a BACKGROUND window macOS renders the accent desaturated, so a
   screenshot pair is not evidence — look at the live frontmost window.
2. Every control is keyboard reachable: Tab cycles in label → control order per section.
3. Hover a sidebar row: the row highlights and the close button appears in the trailing
   slot, including when the pointer moves between rows without leaving the sidebar (the
   automated `smoke-hover-close-button.ui` can only run in an unlocked session with the
   app frontmost; it SKIPs otherwise).


---

## M10 — Activity panel (SPEC §3.15)

The automated scripts (`scripts/ui-tests/activity-*.ui`, `make ui-test`) already drive the
open/close paths, real CPU and memory loads, and the row layout. This checklist is for a
human pass on what a script cannot feel.

### 1. Opening and closing

1. **⌘⌥M** opens the panel; View ▸ **Activity** too, and the sidebar gear's right-click menu
   (**Activity…**). There is no Settings-window button for it since M11 (§3.14.2, §3.15.1).
   Opening twice focuses, never duplicates.
2. **Esc** closes it; ⌘W closes it while the panel is key. The main window keeps running.
3. While closed, the panel must cost nothing (no sampling); open, it stays a few percent of
   one core in a release build (`docs/perf.md` has the numbers).

### 2. What the rows show

1. With tabs running shells, each row shows that tab's foreground process tree CPU and
   memory; the order matches the sidebar, sub-agent rows are indented under their tab, and
   the numeric columns keep their edges (tabular figures).
2. Run `yes > /dev/null` in one tab: its row climbs to ~100% of one core and the Total
   climbs with it; press ⌃C and the row falls back to ~0.
3. Allocate memory in a tab (e.g. `python3 -c "b = bytearray(200_000_000); input()"`): its
   row and the Total grow by ~200 MB while it runs.
4. An app running claude/codex in a tab shows the agent's processes in that tab's row, not
   in a separate one.

### 3. Refresh and honesty

1. Values tick about once a second while the panel shows and freeze when it is closed
   (reopen and they resume).
2. The panel is a small floating panel with its own title bar; it never covers the sidebar
   or steals the terminal focus permanently.
3. Closing the main window closes the panel with it (the app cannot linger with only the
   panel open).


---

## M11 manual tests: trimmed Settings, working theme switch, terminal header title

Short human checklist (the driver scripts cover the same paths; this is the eyeball pass).
Run the app with `make run` (or `cargo run` for development).

### 1. Settings window (SPEC §3.14.2)

1. ⌘, (or the sidebar gear): one window, 520 pt wide, everything visible without scrolling.
2. Sections, in order: **Appearance** (Mode System/Light/Dark, Light theme, Dark theme),
   **Sidebar** (Compact rows, Show path), **Tabs** (Restore tabs on launch, Confirm closing a
   busy tab), **Notifications** (Enabled), then **Open config file** and **Set Up Agent
   Status…** at the bottom (no heading).
3. The Activity panel is NOT in the window any more: ⌘⌥M and the gear menu still open it.
4. Every switch still writes `config.toml` immediately (open the config file and watch);
   comments and unknown keys survive.

### 2. Theme switching (SPEC §3.14.3)

5. With a Ghostty config that uses the same theme on both sides
   (`theme = light:Catppuccin Mocha,dark:Catppuccin Mocha`), flip Mode to **Light**: the
   terminal turns Catppuccin Latte (light). Flip to **Dark**: back to Mocha. The pop-ups show
   `Catppuccin Latte` / `Catppuccin Mocha`.
6. Pick another bundled theme in a pop-up: the terminal recolours at once (that side), and
   only `light_theme`/`dark_theme` appeared in `config.toml`. Restart: the choice survived.
7. Mode **System** follows macOS again. Remove the Ghostty `theme` line: defaults Latte/Mocha.

### 3. Terminal header title (SPEC §3.2.5)

8. The active tab's title sits centred above the terminal, in the muted title font, vertically
   centred on the traffic lights. It follows a rename (⌘⇧R) and tab switches (⌘1/⌘2) instantly.
9. Type `printf '\033]0;hello title\007'; sleep 3` in a tab: the header shows `hello title`
   while the command runs and returns to the directory name at the prompt.
10. Drag the window by the header band; double click zooms; clicks do nothing to the tabs.
11. ⌘B collapses the sidebar: the title stays centred and clears the traffic lights.

### 4. Safety rails

12. An invalid `config.toml`: the controls disable, the file is not modified, the footer
    buttons still work.
13. `custom_themes = true` in an old `config.toml`: Flaude starts fine, the key stays in the
    file, nothing rewrites it.

### 5. Appearance robustness (SPEC §3.6.2, §3.14.3 hardening)

14. Mode **System**, app running: flip macOS between Light and Dark (System Settings ▸
    Appearance). The terminal, sidebar, header title and any open Settings window or
    Activity panel recolour live, without switching tabs. With mode **Light** or **Dark**
    forced, the same flip changes nothing.
15. Forced **Light** on a dark Mac: the whole app is light, then ⌘T — the new tab's
    terminal is light too (its surface follows the forced mode, not the system).
16. Edit the Ghostty `theme` line while Flaude runs (any Ghostty config file it loaded,
    including `[ghostty] extra_config`): within a second the resolution follows — the
    pop-ups, the override line Flaude writes, and the terminal colours. A theme FILE edit
    only takes effect after the config re-resolves (touch the config or reload); Ghostty
    does not watch theme files.
17. Name a theme Flaude cannot find (typo in `light_theme`, or an unknown name in the
    Ghostty `theme`): one banner notice names it, the terminal keeps working with the
    rule-3 defaults, and nothing garbage is written into Flaude's override layer. Fix the
    name and the notice is gone on the next reload.
18. Put a theme file in `~/.config/ghostty/themes` (or `$XDG_CONFIG_HOME/ghostty/themes`),
    launch Flaude: the Settings pop-ups list it next to the bundled ones; picking it
    recolours that side. A theme file at an absolute path also works as a theme name.
19. Rapid toggling: flip Mode twenty times in a row (Light/Dark/System), ending on Dark.
    Tokens, both Settings pop-ups, the header title, the sidebar, the Activity panel and
    every tab's terminal end up consistent Dark; closing (Esc) and reopening Settings
    keeps it dark; no flash of the wrong theme at launch.

### 6. Agent marks (SPEC §3.8.2)

1. Start each agent (`claude`, `codex`, `gemini`, `opencode`, `aider`, `amp`) in its own
   tab (a tab you do not have the real binary for can be set from the driver:
   `set-agent-kind <tab> <kind>`, used by `scripts/ui-tests/agent-marks.ui`). Compare the
   rows against the §3.8.2 table: each agent shows its OWN mark — Claude's 12-ray
   starburst, Codex's six-lobed knot, Gemini's four-point sparkle, OpenCode's framed
   block, Aider's chevron-over-bar, Amp's bolt — recognisably different from each other
   and from a plain shell's `❯` at sidebar size.
2. Sub-agent rows under a Claude tab show the parent's mark in the faint token; unknown
   agents show the diamond.
3. Switch Light/Dark (§5): the marks stay the same drawings, only the tint changes; no
   per-agent colours anywhere; marks and titles share their left edges across all rows.

Note for scripted checks: a tab's shell runs through macOS `login(1)`, so `$HOME` inside
a tab is the REAL home even when Flaude itself runs with a throwaway HOME — driver
scripts must derive test paths from `$FLAUDE_CONFIG`/`$FLAUDE_STATE_DIR`, never `$HOME`.

`make check`, `make ui-test` and `make app` are the automated gates.


---

## M12 manual tests — pinned tabs, tab colours, owner/guest session

Run from a build (`make app` or `cargo run`). Use a throwaway state dir so your real
session is untouched, e.g.:

```sh
export FLAUDE_STATE_DIR=/tmp/m12-state FLAUDE_RUN_DIR=/tmp/m12-run FLAUDE_CONFIG=/tmp/m12-config
mkdir -p $FLAUDE_STATE_DIR $FLAUDE_RUN_DIR $FLAUDE_CONFIG
./target/debug/flaude
```

1. **Pin two tabs, quit, relaunch.** Open three tabs, rename two (`⌘⇧R`) "api" and
   "docs", `cd /tmp` in them, pin both (`⌘⌥P`). They move above a hairline divider in the
   sidebar, in pin order. Quit (`⌘Q`), relaunch with the same state dir: both come back
   pinned above the divider, titled and coloured as before, and each opens in `/tmp`.
2. **Reopen tabs off.** In Settings turn **Reopen tabs on launch** off, open an extra
   unpinned tab, quit, relaunch: only the pinned tabs return.
3. **A second Flaude while one runs.** With the first instance running, start a second one
   with the *same* state dir. It is a guest: the log (run dir) says
   `guest: another Flaude owns the session…`, it shows one fresh empty tab, the sidebar
   has no divider and none of the owner's tabs. Quit the guest, then quit the owner; the
   owner's `state.json` still has all its tabs (the guest never wrote it). Start the app
   once more: everything restores.
4. **Kill the owner.** Start the owner, start a guest, `kill -9` the owner, start a new
   instance: it becomes the owner (the lock freed) and restores the saved session.
5. **Colours in Light and Dark.** Open five tabs: their icons get five distinct hues
   (no tinted rows, no edge bars), readable in both System Light and Dark (⌘, → appearance, or `ghostty_conf
   theme` switch). A spawned tab (`flaude-ctl tab new` inside a tab) shows the same hue as
   its parent. The active tab's header title has a small dot in the tab's hue before it.
6. **Color menu.** Right-click a row: **Color ▸** shows eight coloured circles plus
   **Automatic**, with a check on the current choice. Pick a different hue: the row's icon
   and the header dot change at once, and the choice survives quit + relaunch.
   Pick **Automatic** to return to the assigned hue. Switch Settings **Tab colors** off:
   the icon hues and the header dot disappear immediately (and come back when re-enabled).
7. **⌘⌥P.** With a tab active, `⌘⌥P` pins it; again unpins it. The Shell menu item flips
   between "Pin Tab" and "Unpin Tab".
8. **The divider is a wall.** Try to drag a pinned tab below the divider and an unpinned
   tab above it: both are refused (no reordering happens). `⌘⌥↓` on the lowest pinned tab
   does nothing; inside a group reordering works. `⌘2` selects the second *visual* tab.
9. **Close a pinned tab.** Closing a pinned tab removes its pin for good; relaunch does
   not bring it back. Closing a pinned tab with a running process still asks first.

Automated coverage: `scripts/ui-tests/pin-*.ui`, `color-*.ui`, `guest-instance.ui`,
`settings-sidebar-colors.ui` (run with `make ui-test`).


---

## Sidebar rows (owner checklist)

Run on `target/Flaude.app`, in Dark and Light.

1. **One calm line for plain shells.** Open a tab and leave it: its row is one line (the
   title is the path) and about 30 pt high. `cd` somewhere else: the title follows, still one
   line. Rename the tab to something that is not the folder name: the path appears as a second
   line and the row grows to 40 pt, smoothly. Rename it back to the path: one line again.
2. **A second line only when it says something.** Start Claude in a tab: while it works the row
   is two lines (activity under the title); when it finishes the activity disappears and a
   tab named after its folder goes back to one line.
3. **Colour lives in the icon.** Every icon has its own muted hue; no row has a coloured
   background or an edge bar. The selected row has the soft fill, hover a lighter one.
4. **Status on the icon.** Working: a ring turns around the icon. Needs your input: an amber
   badge on the icon's top-right corner. Done (when you are in another app): a green badge.
   The right edge of the row is empty except for the pin, the × on hover and the ⌘ number hints.
5. **Sub-agents.** Rows under a working Claude tab keep the guide line, the faint parent mark
   and a spinner at their right edge.
6. **Settings.** Compact rows on: every root row is one line. Show path off: same. Tab colors
   off: icons go back to muted grey (agents) and faint (shells).


---

## Sub-agent viewer (owner checklist)

Run on `target/Flaude.app` with the hooks installed (see RELEASE.md) and a new Claude session.

1. Ask Claude to run a sub-agent (for example "launch an Explore agent to scan this repo"). Its
   row appears under the tab. Click it: a panel opens beside the terminal with the heading
   (`Explore · running`), the TASK, and the agent's tool calls as it makes them. The terminal
   stays visible and usable.
2. While the agent works, the panel keeps filling in without any action, and stays at the bottom
   unless you scrolled up. When it finishes the heading says `finished`.
3. Drag the divider between terminal and panel: both resize, the terminal never gets narrower
   than about 320 pt, the panel never narrower than about 260 pt. Resize the window: the panel
   keeps its width, the terminal takes the change. ⌘B with the panel open slides the sidebar.
4. Click a second sub-agent row: the panel switches to it. Click ×: the panel closes and the
   terminal gets its full width back; opening it again restores the last width.
5. Switch Light/Dark: the panel recolours at once (background, text, × and the red of a failed
   result).
6. A sub-agent whose transcript Flaude cannot find shows a plain message, not an empty panel.
   If it always says "Waiting for this agent's transcript to appear", the file is not where
   Flaude looks (`<session>/subagents/agent-<id>.jsonl`): tell me the real path.
7. Privacy: close the panel; nothing about the transcript appears anywhere (no log, no
   `state.json` entry).


---

## M15 — Worker jobs (owner checklist)

Everything here runs against your normal Flaude app and your real agent CLIs. The automated
side (chaos kills, caps, grace expiry, the sidebar states) is covered by
`crates/flaude-ctl/tests/{jobs.rs,orchestration.rs}` and the `worker-job-*.ui` driver scripts;
this checklist covers the parts only a human with real workers can see. Orchestration
instructions for the agents live in `docs/ORCHESTRATION.md`.

Setup: at least one real worker CLI installed and listed under `[workers]` in
`~/.config/flaude/config.toml` (e.g. `opencode = "opencode run {prompt}"`). Jobs live in
`~/Library/Application Support/Flaude/jobs/`.

### 1. A real worker end to end

1. From a terminal (inside a Flaude tab, so the worker nests), have your orchestrator run:
   ```sh
   flaude-ctl spawn opencode "In one sentence, say what this repository is."
   ```
2. Expect: one line `job <id> <folder>`; a new tab nested under the calling tab; the worker
   CLI running in it; the row shows the working ring while it runs.
3. `flaude-ctl wait <id>` blocks, then prints `<id> done 0 <result path>`.
4. `cat` the result path: it holds the worker's answer, and the terminal in the worker tab
   showed the same output live.
5. Repeat with your other workers (cursor-agent, claude, ...): same flow. A worker whose CLI
   exits non-zero prints `<id> failed <exit> <result path>` from `wait`.

### 2. Five at once, the sixth refused

1. Spawn five workers that take a while (any task that keeps them busy).
2. Expect: five nested worker tabs, all running; `flaude-ctl jobs` lists all five `running`.
3. Spawn a sixth: it is refused at once with
   `flaude-ctl: busy 5 running: <ids>`, exit code 1, no sixth tab, no job folder left behind.
4. `flaude-ctl wait <id>` on any of the five; as they finish, the sixth spawn works again.

### 3. Closing a worker tab

1. With a worker running, close its tab (⌘W).
2. Expect: the tab closes without a busy-confirmation prompt (the wrapper is a known
   short-lived job, its harness gets the hang-up/signal), and `flaude-ctl wait <id>` reports
   `<id> lost -1 <result path>`; the harness process is gone from `ps`.

### 4. A kill -9'd wrapper

1. Find the wrapper: `cat <folder>/pid`, then `kill -9 <pid>` from a terminal.
2. Expect: `flaude-ctl wait <id>` notices without polling and prints `<id> lost -1 <result
   path>` within a couple of seconds of the kill, even though the harness process group may
   still be alive (a dead wrapper is always detected: the lock dies with it).

### 5. Quit and relaunch with a stale job

1. Spawn a worker, then quit Flaude while it runs (⌘Q).
2. With Flaude gone, try `flaude-ctl spawn opencode "hi"` in a plain terminal: an error and
   exit 1, no worker tab, and no orphan folder left in the jobs directory.
3. Make a stale pending job by hand: create `~/Library/Application Support/Flaude/jobs/99/`
   with a `task.md`, a `meta.json` (`version`, `harness`, `cwd`, `start_ms` several minutes
   old) and an empty `lock`, no `status`.
4. Relaunch Flaude.
5. Expect: the running job's tab is not restored (jobs are runtime-only); `flaude-ctl jobs`
   shows the killed-with-the-app job as `lost`; the hand-made pending job reads `lost`
   after its 30 s grace; the sidebar never invents a worker row for a folder whose tab is
   not there.
6. Finished jobs older than 7 days are deleted at launch: drop an old finished folder in
   (with `status`), relaunch, it is gone.

### 6. Privacy spot-check

1. `ls -la ~/Library/Application Support/Flaude/jobs/`: the folder is `drwx------` (0700) and
   each job folder 0700 with `task.md`/`result.md`/`status` 0600.
2. The task and result text appear nowhere in Flaude's UI beyond the tab's own terminal: no
   notification body, no log line, no `state.json` entry carries them.
