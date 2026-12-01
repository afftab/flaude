# M8 manual test checklist: session titles from the status line, background-aware status (SPEC §3.11, §3.12, §3.13)

Needs a real person and a real Claude Code. Scripted coverage (bridge chaining, installer, reducer,
handler rule, title hint) is in the unit tests and a fake-input end-to-end run is in the task report;
this checklist is for the real hook and status-line streams, whose shapes cannot be scripted.

Use a bundled build: `make app`, then `open -n target/Flaude.app` (add `--env FLAUDE_STATE_DIR=/tmp/flaude-m8-state`
to keep your real state untouched). Sections 1–3 build on the hooks of M5 (`$CTL install-hooks claude`);
section 5 works without hooks.

Throughout, `CTL=/path/to/Flaude.app/Contents/MacOS/flaude-ctl` (inside a Flaude tab `$FLAUDE_CTL` is set and
`flaude-ctl` is on `PATH`). `watch -n 0.2 '$CTL tab list --json'` in another terminal shows each tab's
`title` and `status` as the app resolves them.

## 1. Install the status-line bridge on a COPY first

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

## 2. The title arrives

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

## 3. Background work keeps the tab Working (hooks required)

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

## 4. Esc during work — WRITE DOWN what you observe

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

## 5. Title-spinner calibration (`sidebar.title_status`, no hooks needed)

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

## 6. Uninstall everything

```sh
$CTL uninstall-statusline --dry-run   # preview
$CTL uninstall-statusline             # your original statusLine command back (or the field removed)
$CTL uninstall-hooks claude --dry-run
$CTL uninstall-hooks claude
```

Check: `cat ~/.claude/settings.json` has no `statusLine` with `flaude-ctl` and no `FLAUDE_CTL` entries;
the `.bak-*` files next to it can be deleted. Set `title_status = false` (or remove the line) and unset
`FLAUDE_LOG_TITLES`; delete `/tmp/flaude-titles.log`.
