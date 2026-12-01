<h1 align="center">Flaude</h1>

<p align="center">
  <b>A native macOS terminal built for running CLI agents.</b><br>
  Vertical tabs, a real <a href="https://ghostty.org">Ghostty</a> terminal in every tab, and a sidebar that shows what each agent is doing.
</p>

<p align="center">
  macOS 13+ · Apple Silicon · Rust + AppKit · MIT
</p>

---

Run `claude`, `codex`, `gemini`, `opencode`, `aider`, `amp`, `vim` or plain `zsh`: every tab is an
independent PTY with your login shell. Flaude recognises the agent on its own, and with opt-in hooks
it shows **working**, **needs input** or **done** at a glance, so you can leave five agents running
and still know which one wants you.

## Highlights

| | |
|---|---|
| **Native, not Electron** | AppKit window and sidebar in Rust (`objc2`); rendering is libghostty on Metal. Idle CPU is 0%, cold launch to a shell is about 260 ms. |
| **Agent-aware tabs** | Each agent gets its own mark and title with zero setup. Hooks add a status dot, a live subtitle and Dock-badge and notification alerts. |
| **Sub-agents as nested rows** | Claude Code and Codex sub-agents appear under their tab while they run. Click one to read its transcript live beside the terminal. |
| **Delegate to other agents** | `flaude-ctl spawn opencode "fix the test"` hands a task to another agent CLI and shows it as a nested tab. Up to 5 workers, no protocol or MCP server. |
| **Your Ghostty config** | Fonts, themes, cursor and scrollback come from the Ghostty config you already have. |
| **Calm by design** | Pinned tabs, eight muted tab colours, session restore, one window, no git features, no telemetry. |

## Quick start

```sh
# once: Xcode, the Metal toolchain, Zig 0.16 and Rust 1.95+ (see Requirements below)
make ghostty      # build the pinned libghostty (cached)
make run          # build target/Flaude.app and open it
```

Then press `⌘T` for a tab and start your agent. Agent status needs one opt-in step:
Settings (`⌘,`) ▸ **Install agent hooks**, or run `flaude-ctl doctor` to see what is connected.
Hooks are backed up before they are touched and can be removed exactly (see Uninstall).

## Documentation

| Read | For |
|---|---|
| [`SPEC.md`](SPEC.md) | The source of truth: behaviour, visuals, milestones |
| [`CLAUDE.md`](CLAUDE.md) | Working rules, quality gates and the UI-test driver |
| [`docs/ORCHESTRATION.md`](docs/ORCHESTRATION.md) | One orchestrator agent delegating to worker agents |
| [`docs/BACKLOG.md`](docs/BACKLOG.md) | What is open, parked and left on purpose |
| [`docs/perf.md`](docs/perf.md) | Launch, tab-switch and idle measurements |
| [`docs/manual-tests/`](docs/manual-tests) | Owner checklists per milestone and per release |

## Every feature, in detail

- Native AppKit window and sidebar (Rust via `objc2`); terminal rendering is libghostty (Metal).
- Tabs: independent PTY + login shell per tab, drag to reorder, rename, move, close with
  confirmation when a process is still running.
- Reuses your existing Ghostty config for fonts, themes, cursor, and scrollback.
- Agent-aware tabs: starting `claude`, `codex`, `gemini`, `opencode`, `aider` or `amp` in a tab
  marks it at once with its own small vector mark (SPEC §3.8.2: a starburst for Claude, a knot for
  Codex, a sparkle for Gemini, a terminal block for OpenCode, a chevron-over-bar prompt for Aider,
  a bolt for Amp, a diamond for anything else — one themed colour, no per-agent colours) and uses
  the agent's own terminal title when
  it has one (else the directory name), with no setup; the tab reverts to a plain shell (`❯`) when
  the agent exits. With agent hooks
  (`flaude-ctl`, opt-in) the subtitle also shows the current activity, a status dot shows
  working / needs input / done, a tab waiting on background sub-agents stays Working
  (`Background: subagent`), and sub-agents (Claude Code's Task tool, Codex sub-agents)
  appear as nested rows under their tab while they run. An optional status-line bridge shows
  Claude Code's own session title as the tab title without changing your status line.
  Flaude adds its Claude Code hooks by itself when they are missing (with a backup).
- Sub-agent viewer: click a sub-agent's row and its transcript opens in a panel beside the
  terminal (task, replies, tool calls and results), following the file live while the agent runs.
  Flaude reads only that agent's transcript, only while the panel is open, and keeps nothing.
- Tabs that agents open themselves: `flaude-ctl tab new` from inside a tab nests the new tab
  under it (guide line, own terminal, own status); closing the parent promotes them.
- Session persistence: tabs and window layout are restored on launch. Pinned tabs always
  come back (as bookmarks in their pinned directory), the unpinned ones only when
  **Reopen tabs on launch** is on.
- Pinned tabs: pin a tab (⌘⌥P, Shell ▸ Pin Tab, or the row context menu) to park it above a
  hairline divider at the top of the sidebar; it becomes a bookmark that always reopens in
  its pinned directory, and dragging or reordering never crosses the divider.
- Tab colours: every tab gets one of eight muted hues (it tints the tab's icon, and a dot
  before the header title); a spawned tab shares its parent's hue, and you can pick a hue
  (or Automatic) in the row context menu under **Color**. Turn it off with the **Tab
  colors** switch in Settings.
- One session per state directory: the first Flaude owns the session; a second launch
  while the first runs starts as a *guest* with one fresh tab, restoring nothing and never
  touching the owner's saved session (the lock is released when the owner exits, even
  after a crash).
- Notifications and a Dock badge when a background tab needs input or finishes.
- Find in terminal, clear screen, font size shortcuts, collapsible sidebar.
- Terminal header title: the active tab's title sits centred in the 44 pt header row above
  the terminal (the drag area), following renames, agent titles and tab switches.
- Settings window (⌘, or the sidebar gear): one small window, every change written to
  `config.toml` immediately with comments preserved — appearance mode (System/Light/Dark)
  plus Light/Dark theme pickers, compact rows and path in the sidebar, tab restoring and
  busy-tab confirmation, notifications, and buttons to open the config file or set up
  agent status. Light/Dark always change the terminal: Flaude resolves a distinct pair
  (defaults Catppuccin Latte / Catppuccin Mocha) even when your Ghostty `theme` uses the
  same theme on both sides. Theme pickers list your own Ghostty themes
  (`~/.config/ghostty/themes` or `$XDG_CONFIG_HOME/ghostty/themes`) alongside the bundled
  ones; unknown theme names fall back with a one-time notice instead of breaking the
  terminal.
- Activity panel (⌘⌥M, the View menu, or the gear): per-tab CPU and memory of the
  foreground process tree (shell + descendants), sampled only while the panel shows, with
  a Total row; sub-agents appear indented under their tab.

## Requirements

- macOS 13+ on Apple Silicon. The build is arm64-only (Ghostty and the app are built for the host architecture); Intel and universal builds are not set up or tested.
- Xcode (command line tools are not enough for the Ghostty build)
- Xcode Metal Toolchain: `xcodebuild -downloadComponent MetalToolchain`
- Zig 0.16 exactly: `brew install zig@0.16` — plain `zig` is 0.17 and the build will refuse it
- Rust 1.95+

## Build and run

```sh
make ghostty      # build the pinned libghostty (cached in vendor/.build)
make check        # fmt + clippy (debug and release, -D warnings, complexity gates) + tests + gate self-checks (~20 s)
make ui-test      # drive the real UI with synthetic events, 4 scripts at a time (~100 s; debug builds, SPEC §11.4)
make complexity   # cyclomatic-complexity report (informational; fails over the hard limit 15)
make app          # assemble the release target/Flaude.app (ad-hoc signed; built aside and swapped in only when complete)
make bundle-check # static checks of the bundle + proof that a failed build leaves the old one intact
make run          # build the bundle and open it
```

`scripts/leak-check.sh` (debug-only, about 4-5 minutes; `LEAK_QUICK=1` for a 3-minute version) is the leak gate: it drives tab
open/close, Settings, rename and hook-event cycles in a throwaway environment, then
`scripts/leak-gate.py` decides on the medians of three readings per phase — whole-run
drift limits, monotone-rise trend, RSS bound, and real `leaks` entries mentioning
Flaude only. Details in `CLAUDE.md`.

`cargo run` also works unbundled for development (resources resolve from `vendor/.build`);
desktop notifications require the bundled app.

For developers: UI behaviour is regression-tested by an in-process input driver that posts real
`NSEvent`s into the app's own event queue (no OS Accessibility permission, no stealing focus).
`scripts/ui-tests/*.ui` scripts click, type and assert tab titles/focus; `scripts/ui-test.sh
<script>` runs one, `make ui-test` runs all. The format is documented in `CLAUDE.md` and at the
top of `crates/flaude/src/debug_input/mod.rs` (debug builds only).

## Keyboard shortcuts

Defaults; every one can be remapped under `[keybinds]` in the config file. `⌘1`–`⌘8` select tab
N, `⌘9` the last tab. Numbering follows the sidebar order, so nested (agent-spawned) tabs count
too.

| Action | Shortcut |
|---|---|
| New Tab | `⌘T` |
| New Tab in Directory… | `⌘⇧T` |
| Close Tab | `⌘W` |
| Close Window | `⌘⇧W` |
| Rename Tab | `⌘⇧R` |
| Pin / Unpin Tab | `⌘⌥P` |
| Next Tab | `⌃Tab` (alt: `⌘⇧]`) |
| Previous Tab | `⌃⇧Tab` (alt: `⌘⇧[`) |
| Jump to Next Needing Input | `⌘J` |
| Move Tab Up / Down | `⌘⌥↑` / `⌘⌥↓` |
| Toggle Sidebar | `⌘B` |
| Clear Screen | `⌘K` |
| Find… | `⌘F` |
| Find Next / Previous | `⌘G` / `⌘⇧G` |
| Settings… | `⌘,` (the config file itself: Settings ▸ Open config file) |
| Activity… (panel) | `⌘⌥M` |
| Increase / Decrease / Reset Font Size | `⌘+` / `⌘-` / `⌘0` |
| Copy / Paste / Select All | `⌘C` / `⌘V` / `⌘A` |
| Quit (confirms when a tab is busy) | `⌘Q` |

## Configuration

Flaude's own settings live in `~/.config/flaude/config.toml`. A wrong value costs only its own
setting (a banner names the line and key); a syntax error falls back to these defaults. Terminal appearance (font, theme, cursor, scrollback, option-as-alt,
…) is **not** duplicated here — it comes from your [Ghostty config](https://ghostty.org/docs/config).

```toml
[general]
restore_tabs = true
install_hooks = true          # add Flaude's hooks to Claude Code's settings.json when missing
on_exit = "banner"            # banner | close | restart
close_last_tab = "new_tab"    # new_tab | close_window
confirm_close_busy = true
default_cwd = "~"

[sidebar]
width = 232                   # 168–320, points; the default width. A width you dragged is remembered until you change this value
show_cwd = true
compact = false
vibrancy = false
tab_colors = true             # a subtly different hue per tab (row accent + header dot)
agent_activity = true         # agent activity replaces the path in the subtitle while it runs
show_subagents = true         # sub-agents as nested rows under their tab while they run
detect_agents = true          # mark tabs that run claude/codex/gemini/… without hooks
title_status = false          # experimental: working/idle from a detected agent's title spinner

[notifications]
enabled = true
sound = false

[appearance]
mode = "system"               # system | light | dark — forces NSApp appearance and the
                              # Ghostty colour scheme
light_theme = ""              # theme name for light mode, e.g. "Catppuccin Latte"
dark_theme = ""               # theme name for dark mode, e.g. "Catppuccin Mocha"
                              # unset sides resolve from your Ghostty `theme` spec; a pair
                              # with the same theme on both sides (or no theme at all)
                              # becomes Latte (light) / Mocha (dark), so Light/Dark always
                              # change the terminal. Flaude writes the resolved pair after
                              # your Ghostty config; your files are never edited.
                              # Theme names may come from your own themes dir
                              # ($XDG_CONFIG_HOME/ghostty/themes, else
                              # ~/.config/ghostty/themes — Ghostty searches it before its
                              # bundled ones) or be absolute paths to a theme file. A name
                              # that matches nothing is reported once as a banner notice
                              # and that side falls back per the rules above; the terminal
                              # never breaks.
                              # (`custom_themes` is obsolete: still tolerated, ignored.)

[keybinds]
new_tab = "cmd+t"             # action id = chord; chords need cmd or ctrl. Ids: new_tab,
                              # new_tab_in_directory, close_tab, close_window, rename_tab,
                              # pin_tab, next_tab, next_tab_alt, previous_tab,
                              # previous_tab_alt, jump_needs_input, move_tab_up,
                              # move_tab_down, toggle_sidebar, activity, clear_screen, find,
                              # find_next, find_previous, open_config (Settings), increase_font,
                              # decrease_font, reset_font

[ghostty]
# optional path to a Flaude-specific Ghostty config, layered after your own
extra_config = "~/.config/flaude/ghostty.conf"
```

Environment overrides:

| Variable | Effect |
|---|---|
| `FLAUDE_CONFIG` | Path to the config file (default `~/.config/flaude/config.toml`) |
| `FLAUDE_STATE_DIR` | Directory for `state.json` (default `~/Library/Application Support/Flaude`) |
| `FLAUDE_RUN_DIR` | Directory for the control socket (default `~/Library/Application Support/Flaude/run`; if the resulting socket path is too long for a unix socket, `/tmp/flaude-<uid>` is used) |
| `FLAUDE_NO_ACTIVATE` | Debug builds only (ignored by the release app): set to `1` to never steal focus at launch; the test runners use it |
| `FLAUDE_LOG_TITLES` | Path of a log file that receives every raw terminal-title report (`timestamp<TAB>tab_id<TAB>title`), to calibrate `sidebar.title_status`; off unless set |

## Agent detection

With no hooks installed, Flaude still recognises agent CLIs by the process that runs in the tab.
It looks at the tab's foreground process when the terminal title changes, a command finishes,
the shell prints a prompt, or you switch to the tab — never on a timer — and matches the
program's name (or, for `node`/`bun`/`python` scripts, the script's name or package path):

| Program | Mark |
|---|---|
| `claude` (native install or npm `@anthropic-ai/claude-code`) | a 12-ray starburst |
| `codex` (native binary or npm `@openai/codex`) | a six-lobed knot |
| `gemini` (`@google/gemini-cli`) | a four-point sparkle |
| `opencode` | a framed terminal block |
| `aider` | a chevron over a bar |
| `amp` | a lightning bolt |
| anything else (`vim claude.md`, `less claude.md`, …) | a solid diamond |
| a plain shell | the text glyph `❯` |

What you get automatically: the mark, the agent's terminal title as the tab title (status glyphs
such as `✳` or a braille spinner stripped; a bare `Claude Code`, `Codex`, or a bare version number
such as `2.1.330` counts as empty and falls back to the directory name), and the path as the
subtitle. When the agent exits, the row returns to `❯` and the directory name (then your shell's
own title, if your prompt sets one). Titles still resolve as: your rename, else the hook session
title, else the (agent-cleaned) terminal title, else the working-directory basename.

Reality check: recent Claude Code versions mostly set a static `Claude Code` title, or just their
version number, so an agent tab without hooks usually shows the directory name. The richer session
title comes from hooks (`session_title`) or from the Claude status line (see *Session title from the
status line* below). On this machine
Claude Code is the native install — `~/.local/bin/claude` is a symlink to the version-numbered
binary `~/.local/share/claude/versions/2.1.330` — which detection still matches (by the invoked
name and the install directory, not by the file name), and whose `2.1.330` title shows as the
directory name.

What still needs hooks: the activity subtitle, the needs-input / done status dot, notifications,
and sub-agent rows. Hooks add those on top; while a hook session is active its kind wins over the
detected one, and a rename wins over both. (The experimental `sidebar.title_status` can derive a
working dot from the title spinner alone; see below.)

Set `sidebar.detect_agents = false` in the config to turn detection off (it reloads live); hooks
keep working. `flaude-ctl tab list --json` reports each tab's `agent_kind` (`claude`, `codex`,
`gemini`, `opencode`, `aider`, `amp`, `other`; absent for a plain shell).

## Agent status

The sidebar can show, per tab: the agent's own vector mark (SPEC §3.8.2; a plain shell keeps
`❯`), the agent session title as the tab title, an activity subtitle while the agent
works (e.g. `Editing`, `Running command`, `Waiting for you`), and a status dot at the row's
trailing edge. Titles resolve as: your rename, else the newest non-empty agent session title
(from a hook's `session_title` or from the status line, see below), else the terminal title,
else the working-directory basename.

Status dots (the same marks on every row, tab or sub-agent): spinning arc = working; orange = needs
your input; green = finished (clears when you activate the tab); a small dot = terminal bell. A desktop
notification and Dock badge fire when a background tab needs input or finishes.

Sub-agents: while an agent delegates (Claude Code's Task tool, Codex sub-agents), each sub-agent is a
compact nested row under its tab, joined to the tab's glyph by a thin guide line: the agent's mark in a
faint tone, then `Explore · Searching` (its type, then what it is doing). A finished sub-agent shows
the green dot and its row disappears about 3 seconds later; when the tab's agent finishes, all of its
rows go at once. More than 4 running sub-agents show 3 rows plus a `+N more` row. Clicking a nested row
selects the tab it belongs to; nested rows cannot be dragged or closed. Set `sidebar.show_subagents =
false` in the config to hide them (the tab's own dot still follows them).

This is driven by agent hooks. **Flaude installs them for you** the first time it runs with Claude
Code present (and again whenever one is missing): it merges its entries into
`~/.claude/settings.json`, keeps your own settings, writes a timestamped backup first, and shows a
notice. Start a **new** Claude session afterwards: a running one keeps the hooks it started with.
Turn it off with **Settings ▸ Install agent hooks** (`general.install_hooks = false`). To preview,
install or remove them by hand, use
`flaude-ctl` (bundled at `Flaude.app/Contents/MacOS/flaude-ctl`, also on `PATH` with `$FLAUDE_CTL`
set inside every tab). For Claude it installs `SessionStart`, `UserPromptSubmit`, `PreToolUse`,
`PostToolUse`, `PostToolUseFailure`, `Notification`, `PermissionRequest`, `Stop`, `StopFailure`,
`SubagentStart`, `SubagentStop` and `SessionEnd`. **Already installed before sub-agents existed?**
Re-run `flaude-ctl install-hooks claude` to add the `SubagentStart` / `SubagentStop` events —
preview with `--dry-run` first; installing is idempotent and never duplicates entries.

**Nothing shows up for a tab?** Run `flaude-ctl doctor` inside that tab. It is read-only and checks, in
order: the tab's environment, the control socket, which hooks Claude Code's `settings.json` has, and
sends a test sub-agent event through the same path real hooks use (a row named `flaude-doctor`
flashes under the tab). Claude Code reads hooks when a session starts, so after installing or
re-installing them, start a **new** Claude session.

```sh
# Always preview first: shows the diff and writes nothing
flaude-ctl install-hooks claude --dry-run

# Or practise on a copy of your settings
cp ~/.claude/settings.json /tmp/claude-settings-copy.json
flaude-ctl install-hooks claude --settings /tmp/claude-settings-copy.json

# Install for real (a .bak-<timestamp> backup is written next to the file)
flaude-ctl install-hooks claude

# Remove again
flaude-ctl uninstall-hooks claude
```

`claude` edits `$CLAUDE_CONFIG_DIR/settings.json` (default `~/.claude/settings.json`). Each hook is
one command line guarded by `[ -n "$FLAUDE_CTL" ]`, so nothing runs outside Flaude. The **Flaude →
Set Up Agent Status…** menu item shows these same commands with a Copy button.

There is no Codex or Gemini hook installer: those agents are detected from their process and
marked in the sidebar, and their hook events still work over the shared `agent.event` socket if
another tool forwards them. If an earlier Flaude version installed our entry in
`~/.codex/hooks.json`, nothing breaks — `flaude-ctl hook codex <Event>` exits 0 at once and does
nothing; remove the entry whenever you like.

Only typed fields are read from hook payloads (`session_title`, `tool_name`, notification type,
`agent_id`, `agent_type`, background task types, the cron count, `is_interrupt`); file names,
commands, and prompt text are never sent to the app.

### Background work after a turn

Claude Code's `Stop` (and `SubagentStop`) hooks report background tasks (`background_tasks`) and
scheduled crons (`session_crons`) so that "done" can be told apart from "paused, waiting for
background work". Flaude reads only the task types and the cron count from them — never a
description, command or prompt. A `Stop` with background tasks still running keeps the tab
**Working** with the subtitle `Background: subagent` (or `Background: 3 tasks` when several kinds
are mixed), and the sub-agent rows it still lists stay in place. The tab becomes Done (inactive
tab) or Idle only when a later `Stop` / `SubagentStop` reports an empty list, on `SessionEnd`, or
when the agent starts working on its own again. Scheduled crons never keep the tab Working. Stop
events without these fields behave as before.

A `PostToolUseFailure` with `is_interrupt: true` is treated as an interrupt: the tab goes Idle and
its sub-agent rows clear, and the next tool event sets it Working again. Claude Code fires no
`Stop` after a user interrupt, so ignoring the event would leave the spinner on until the next
prompt.

### Session title from Claude Code's status line (optional)

Claude Code gives its AI-generated session title (or the name you set with `/rename` or `--name`)
only to the status-line command it runs, not to hooks. Flaude can sit in front of that command:
`flaude-ctl statusline` reads the JSON Claude Code sends, passes three typed fields (`session_id`,
`session_name`, model display name) to the app, then runs your own status-line command with the
same input and passes its output and exit code through unchanged. With no status line of your own
it prints nothing. Your status line looks exactly as before, and the tab title becomes Claude's
session title (a tab rename still wins). The installed command is guarded: if `flaude-ctl` is ever
missing (the app was moved, deleted or rebuilt), the original status-line command runs directly,
so your own status line keeps working.

```sh
# Always preview first: shows the diff and writes nothing
flaude-ctl install-statusline --dry-run

# Practise on a copy of your settings
cp ~/.claude/settings.json /tmp/claude-settings-copy.json
flaude-ctl install-statusline --settings /tmp/claude-settings-copy.json

# Install for real (a .bak-<timestamp> backup is written next to the file)
flaude-ctl install-statusline

# Undo: your original command is restored exactly, or the field removed if there was none
flaude-ctl uninstall-statusline
```

- No `statusLine` yet: Flaude sets `{"type": "command", "command": "<flaude-ctl> statusline"}`.
- You have one of type `command`: its command becomes
  `<flaude-ctl> statusline --chain-b64 <base64 of your command>`; every other field (`padding`,
  `refreshInterval`, …) is kept, and uninstall restores your command exactly.
- Another `statusLine` type, or invalid JSON: refused, nothing is written. Installing twice changes
  nothing.
- `statusLine` is a single slot per settings scope and a **project-level** `.claude/settings.json`
  overrides the user-level one, so the bridge only applies in projects that do not set their own
  `statusLine` (or set it to the bridge too).
- The file is `$CLAUDE_CONFIG_DIR/settings.json` (default `~/.claude/settings.json`), the same file
  as the hooks; both coexist. Outside Flaude (no `FLAUDE_SOCKET` / `FLAUDE_TAB_ID`) the command
  only chains. The **Set Up Agent Status…** menu item lists these commands too.

### Working/idle from the title spinner (experimental, off by default)

Without hooks, a detected agent's terminal title often carries a braille spinner while it works.
This is community-reported, not documented, so it ships off. With `sidebar.title_status = true`,
a tab with a detected agent and **no** hook session shows Working while its terminal title starts
with a braille character, and idle when it starts with `✳` or has no status glyph. Hook data
always wins when a hook session is active.

To check the rule against your Claude Code version, launch Flaude with
`FLAUDE_LOG_TITLES=~/flaude-titles.log`: every raw title report is appended as
`timestamp<TAB>tab_id<TAB>escaped title`, in release builds too. Nothing else is logged, and
nothing at all unless the variable is set. The procedure is in
`docs/manual-tests/milestones.md`.

## Tabs that agents open themselves

Any program running inside a tab — an agent, a build script, you over `ssh` — can open another
tab with `flaude-ctl tab new`. The new tab is a real tab with its own terminal, nested under the
tab that created it:

```sh
flaude-ctl tab new                          # nested under this tab, in this tab's cwd
flaude-ctl tab new --cwd ~/src/api --title "api tests"
flaude-ctl tab new --run "claude -p 'write tests for utils' && exit"
flaude-ctl tab new --no-parent              # a top-level tab even from inside one
flaude-ctl tab new --parent <tab-id>        # name the parent explicitly
```

- **Nesting**: the parent defaults to `$FLAUDE_TAB_ID` (set in every tab's shell). Unknown
  parent ids create top-level tabs. Only one level exists: a tab spawned from a nested tab
  attaches to the same top-level tab.
- **cwd**: defaults to the parent tab's current working directory.
- **`--run CMD`** types `CMD` into the new tab's login shell and submits it, exactly as if you
  had typed it: the shell, its environment and job control behave as usual. The limit is
  4 KiB and no control characters at all (tab included, since the shell would complete
  mid-line), enforced by both `flaude-ctl` and the app.
- The new tab's shell also gets `FLAUDE_PARENT_TAB_ID=<parent id>` alongside `FLAUDE`,
  `FLAUDE_TAB_ID`, `FLAUDE_SOCKET` and `FLAUDE_CTL`. The reply to `tab new` (and `tab list`)
  reports the new tab's id and `parent_id`.

A plain note on trust: `--run` adds no new privilege. The control socket is owner-only (the
socket is 0600 in a 0700 directory), and any process of your user that can reach it can already
type into your shells through the terminal. Nothing here is configurable; it is on by default.

**Ordering and closing.** ⌘1–⌘9, ⌃Tab and the number hints follow the sidebar order, and every
real tab counts, nested or not. Closing a parent does not close its spawned tabs: they become
top-level tabs at the parent's position, in their existing order. Reordering (⌘⌥↑/↓ or
dragging) moves a tab among its siblings only; moving a top-level tab moves it with its
children. The tab context menu gains **Detach from Parent**, which promotes a spawned tab to
top level right after its former parent. Nesting survives quit and relaunch (a tab is restored
nested only when its parent is restored too).

The human test procedure is in `docs/manual-tests/milestones.md`.

## Delegating to other agents

Flaude can be the lens on work you hand to other agent CLIs: any orchestrator agent
(OpenCode, Cursor, Claude Code, ...) that can run a shell command hands a task to a worker
agent CLI, and Flaude shows the worker as a nested tab while it runs — no protocol, no tool
schema, no extra setup beyond one config line per tool:

```sh
flaude-ctl spawn opencode "Fix the failing test in crates/api; run cargo test"
flaude-ctl wait <id>      # blocks; prints <id> done|failed|lost <exit> <result path>
flaude-ctl jobs           # what is running, pending, finished
flaude-ctl kill <id>      # end a running job
```

The worker's answer lands in `result.md` inside the job folder (private, under
`~/Library/Application Support/Flaude/jobs/`); at most 5 jobs (`jobs.max_running`) run at
once and a `spawn` over the limit prints `busy` — the orchestrator calls `wait` and retries.
The text to paste into your orchestrator's instruction file, the `[workers]` config table,
and everything else about the flow: `docs/ORCHESTRATION.md`. The human test procedure is in
`docs/manual-tests/milestones.md`.

## Pinned tabs, tab colours, one session per state directory

**Pinning.** ⌘⌥P, `Shell ▸ Pin Tab` or the row context menu pins the active tab. A pinned
tab moves above a hairline divider at the top of the sidebar and keeps a bookmark of its
directory: it reopens there on the next launch even when **Reopen tabs on launch** is off
(pinning is how you keep a tab forever). Pinning a spawned tab detaches it from its parent
first, and a pinned tab never owns children — pinning a parent promotes its spawned tabs,
exactly as closing it would. The menu's **Unpin Tab** removes the bookmark and returns the
tab below the divider; pinning an already pinned tab again only moves its bookmark to the
tab's current directory. Dragging, ⌘⌥↑/↓ and the ⌘1–⌘9 numbering all follow the visual
order (pinned first) and never cross the divider; the context menu is the only way across.

```sh
flaude-ctl tab pin                # pin this tab ($FLAUDE_TAB_ID), or: tab pin <tab-id>
flaude-ctl tab unpin              # the reverse
flaude-ctl tab list               # "*" marks the active tab, "P" a pinned one
```

**Colours.** Each tab carries one of eight muted hues derived from the active theme: it
tints the tab's icon (the agent mark, or the shell chevron), and a small dot before the
active tab's title in the terminal header repeats it. Rows have no coloured background. A tab takes the first unused
hue, wrapping around when all eight are in use; a spawned tab inherits its parent's hue so
one project reads as one colour. Pick a fixed hue (or back to **Automatic**) in the row
context menu under **Color**; the choice is saved with the session. The **Tab colors**
switch in Settings hides all three accents live without losing the stored choices.

**One session per state directory.** The saved session lives in the state directory next
to an `instance.lock` file. The first Flaude to start takes the lock and *owns* the
session: it restores tabs on launch and saves changes. A second Flaude pointed at the same
state directory starts as a **guest**: it logs one line saying so, opens a single fresh
tab, restores nothing, and never reads or writes the saved session — so the owner's tabs
cannot be overwritten by a parallel window of them. The lock is held only for the owner's
process lifetime, so it frees on quit, crash or `kill -9` with no stale-lock handling.
(Settings and `flaude-ctl` never touch the lock.)

The human test procedure is in `docs/manual-tests/milestones.md`.

## Architecture

- `crates/ghostty-sys` — build script and raw bindings that link the pinned libghostty
  (`GhosttyKit.xcframework`) built by `scripts/build-ghostty.sh`.
- `crates/flaude` — the app: AppKit window, sidebar, terminal view (an `NSView` subclass hosting
  the Ghostty surface), tabs/state, theme tokens, config, persistence, control socket.
- `crates/flaude-proto` — the control-socket protocol: request/response types, the server, and
  the agent status state machine, shared by the app and the CLI.
- `crates/flaude-ctl` — the CLI used by hooks (`flaude-ctl hook …`) and for scripting
  (`tab new/list/focus/rename`, `ping`, `install-hooks`, `doctor`) and for worker jobs (`spawn`, `wait`, `jobs`, `kill`).

The app talks to libghostty through a safe wrapper (`crates/flaude/src/ghostty/`): it initialises
the library with a layered config, creates one surface per tab embedded in the terminal view,
receives callbacks (title changes, bells, size needs) through Ghostty's app/surface callbacks, and
sends input and actions (paste, copy, font size, search) through Ghostty's action API. Rendering
stays inside libghostty (Metal); Flaude only provides the views and layout.

## Troubleshooting

- **Metal toolchain missing** — the Ghostty build fails looking for Metal toolchain files. Run
  `xcodebuild -downloadComponent MetalToolchain` and build again.
- **Wrong Zig version** — `error: need zig 0.16.0, found …`. `brew install zig@0.16` and retry;
  the plain `zig` formula (0.17) will not work.
- **Socket path too long** — unix socket paths are limited to ~104 bytes on macOS. If your
  `FLAUDE_RUN_DIR` (or a deeply nested home) makes the path too long, Flaude moves the socket to
  `/tmp/flaude-<uid>` (created `0700` and verified; a suspicious pre-existing directory is refused)
  and `flaude-ctl` discovers sockets in both locations. If no socket can be created at all, a
  banner in the app says so.
- **A `title` line in your Ghostty config is handled automatically.** It would make libghostty drop
  every title the terminal programs set, so Flaude resets the key to unset after loading your config;
  your file is never edited, and the line has no effect in Flaude anyway (the window title is
  Flaude's own). Agent titles work with or without it.
- **Gatekeeper blocks the app** — builds are ad-hoc signed and not notarized. A bundle you built
  yourself opens normally. One that came through a download or AirDrop carries a quarantine flag:
  on macOS 15 and later, right-click → Open no longer bypasses the check; open System Settings ▸
  Privacy & Security and choose **Open Anyway** after the first blocked launch, or remove the flag
  with `xattr -dr com.apple.quarantine /Applications/Flaude.app`.
- **Agent hooks stopped working after moving the app** — installed hooks and the status line point at
  the `flaude-ctl` inside the app bundle. After moving or reinstalling the app, run
  `flaude-ctl install-hooks claude` again (idempotent; preview with `--dry-run`).

## Uninstall

1. Quit Flaude and delete `Flaude.app`.
2. Turn off **Settings ▸ Install agent hooks** first (or Flaude puts the hooks back at its next
   launch), then remove the hooks and the status-line wrapper from Claude Code while the app is
   still there: `flaude-ctl uninstall-hooks claude` and `flaude-ctl uninstall-statusline` (each restores
   your own settings exactly and writes a `.bak-<timestamp>` backup next to the file).
3. Optional leftovers: `~/.config/flaude/` (settings), `~/Library/Application Support/Flaude/`
   (saved tabs, `state.json`, the control socket), and any Flaude notifications in Notification
   Center. Flaude writes nothing else outside these two folders and its temporary
   `$TMPDIR/flaude-<uid>` files, which are removed on quit.

## Licensing

Flaude is MIT. It embeds [Ghostty](https://ghostty.org)'s libghostty (MIT). The UI design was
referenced against supabitapp/supaterm-legacy, which is Elastic License 2.0; Flaude is an
independent Rust implementation and no Supaterm code is included (SPEC §1.3 — had any code been
ported closely, its notice would be kept in `third_party/NOTICES`).
