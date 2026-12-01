# M6 manual test checklist: sub-agents nested in the sidebar (SPEC §3.9)

Needs a real person, a real Claude Code (and optionally Codex). Scripted coverage (reducer, layout,
truncation, click mapping) is in the unit tests; this checklist is for the real hook stream.

Use a bundled build: `make app`, then `open -n target/Flaude.app`. Throughout,
`CTL=/path/to/Flaude.app/Contents/MacOS/flaude-ctl` (inside a Flaude tab `$FLAUDE_CTL` is set and
`flaude-ctl` is on `PATH`).

## 1. Hooks: re-run `install-hooks` (dry-run first, real run second)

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

## 2. See the rows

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

## 3. Esc / interrupt, closing, hiding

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

## 4. Uninstall

`$CTL uninstall-hooks claude --dry-run` to preview, then `$CTL uninstall-hooks claude`: all Flaude
entries (including `SubagentStart` / `SubagentStop`) are removed, your own hooks stay. Codex:
`$CTL uninstall-hooks codex`.
