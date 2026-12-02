# Flaude — SPEC

A native macOS terminal for running CLI coding agents. A tabs sidebar on the left; each tab is an
independent Ghostty terminal session. Written in Rust, embedding libghostty.

Version: v1 (cleaned 2026-11-26) · Platform: macOS 13+ (arm64 first) · Source of truth for behaviour.

**How to read this document.** Section and paragraph numbers (`§3.9.5`, `3.14.3`, `7.1.3e`) are
stable API: code, tests, docs and agent briefs cite them. Numbers are never renumbered or reused;
a paragraph that no longer applies keeps its number with a one-line stub. Acceptance lists are the
test contract. Where tests live: unit tests in the crate that implements the feature,
`make check` (fmt + clippy + tests), UI regression scripts in `scripts/ui-tests/*.ui` run by
`make ui-test` through the in-process input driver (§11.4), human checklists in
`docs/manual-tests/*.md`. Terminal settings themselves come from the user's Ghostty config (§8.2.1).

## Implementation status (2026-11-26)

| Milestone | Status | Verified by |
|---|---|---|
| M0 — Ghostty builds and links | Done (verified) | `make info` prints `1.3.2-dev`; `scripts/build-ghostty.sh` |
| M1 — One window, one terminal | Done (manual checks owed) | owner's daily use; parity with Ghostty.app is human-judged (no file) |
| M2 — Tabs and sidebar | Done (manual checks owed) | `smoke-*.ui`, `rename*.ui`; five live sessions, bell, MRU and drag reorder are human-judged (no checklist file); hover: `docs/manual-tests/milestones.md` §5 |
| M3 — Input completeness | Done (manual checks owed) | `docs/manual-tests/milestones.md` |
| M4 — Persistence, config, polish | Done (manual checks owed) | `cwd-follows-cd.ui`, `pin-restore.ui`, `settings-invalid-config.ui`; `docs/manual-tests/milestones.md` |
| M5 — Agent status (hooks) | Done (manual checks owed) | `crates/flaude-ctl/tests/cli.rs`, `crates/flaude-proto/tests/roundtrip.rs`; `docs/manual-tests/milestones.md` |
| M6 — Sub-agents in the sidebar | Done (manual checks owed) | `status.rs` reducer tests; `docs/manual-tests/milestones.md` |
| M7 — Auto-detected agents | Done (manual checks owed) | `classify.rs` tests; `docs/manual-tests/milestones.md` |
| M8 — Real titles and background status | Done (manual checks owed) | `cli.rs` statusline tests, reducer tests; `docs/manual-tests/milestones.md` |
| M9 — Tabs that agents open themselves | Done (manual checks owed) | `layout.rs` / `tabs.rs` tests, `pin-restore.ui`; `docs/manual-tests/milestones.md` |
| M10 — Rename, Settings window, Activity panel | Done (manual checks owed) | `rename*.ui`, `settings*.ui`, `activity*.ui`; `docs/manual-tests/milestones.md` |
| M11 — Trimmed Settings, theme switch, header title | Done (manual checks owed) | `theme*.ui`, `header*.ui`; `docs/manual-tests/milestones.md` |
| M12 — Tab colours, pinned tabs, owner-only session | Done (manual checks owed) | `color*.ui`, `pin*.ui`, `guest-instance.ui`; `docs/manual-tests/milestones.md` |
| M13 — Live sessions that survive a restart | Dropped (2026-11-26) | stale detached sessions would pile up; no design record is kept (see §12.13) |
| M15 — Worker jobs | Done (manual checks owed) | `crates/flaude-ctl/tests/jobs.rs`, `orchestration.rs`; `worker-job-*.ui`; `docs/ORCHESTRATION.md`; `docs/manual-tests/milestones.md` |

"Done (manual checks owed)" means every automated check passes and the feature is in daily use; the
listed human checklist has not been run end to end against the current build.

---

## 1. Product

### 1.1 Goals
1.1.1 One window, a vertical tabs sidebar, one terminal per tab.
1.1.2 Each tab is a fully independent PTY + login shell. Anything can run in it (`claude`, `codex`, `gemini`, `vim`, `htop`, plain shell).
1.1.3 Terminal quality equal to Ghostty, because it *is* Ghostty (libghostty renders via Metal).
1.1.4 Respects the user's existing Ghostty config (fonts, theme, keybinds).
1.1.5 Fast keyboard-driven tab management.
1.1.6 Optional, lightweight agent awareness: a tab shows *working / needs input / done* (§3.8, §7.3).

### 1.2 Non-goals
1.2.1 **No git worktrees. No git features of any kind.** No branch display, no PR status, no worktree creation, no `wt` helper. A tab is just a directory + a shell.
1.2.2 No split panes and no multiple windows (decided 2026-11-25: the product is a calm single-focus workspace; one agent at a time, several projects as tabs).
1.2.3 No persistence of live processes across app restarts (decided 2026-11-26: live sessions were designed and rejected because detached shells would pile up as stale sessions). Restart restores the tab *list* (names, directories, pins, colours) with fresh shells.
1.2.4 No agent panel, chat UI, iOS app, remote relay, auto-updater, or telemetry.
1.2.5 No Linux/Windows support.
1.2.6 No agent-specific launching logic. Agents are started by typing in the shell.
1.2.7 No Codex or Gemini adapters: no installer, no further work (decided 2026-11-25; the `codex` installer that this line once allowed was removed on 2026-11-26, §7.6.4). Detection, marks and
  the shared `agent.event` socket (§3.10, §7.5.3) stay, so a Codex or Gemini tab is still marked and its events still count if something forwards them. Claude Code's hooks are
  installed automatically when they are missing and Claude Code is present (§3.8.5, decided 2026-11-29: an agent sidebar without them shows almost nothing), unless
  `general.install_hooks = false`; `flaude-ctl install-hooks claude` (§7.6.4) does the same by hand.

### 1.3 Reference
1.3.1 Architecture mirrors **supabitapp/supaterm-legacy** (Swift, last stable v26.4.0, 2026-07-15), minus worktrees and everything in 1.2.
1.3.2 Legacy is under the Elastic License 2.0. We re-implement in Rust and read it for reference. If any code is ported closely, keep its copyright notice in `third_party/NOTICES`.
1.3.3 libghostty (Ghostty) is MIT.

---

## 2. Technology

### 2.1 Stack
| Concern | Choice |
|---|---|
| Language | Rust (stable, edition 2024) |
| Terminal engine + renderer | libghostty (full embedding API, `include/ghostty.h`), static lib |
| Ghostty source | `supabitapp/ghostty` @ `c6b6c2c7cbca6d1408e6aee4cae54f2ee8c2511f` (the commit Legacy pins; Ghostty 1.3.2-dev) |
| Zig | 0.16.0 (the `minimum_zig_version` in that commit's `build.zig.zon`) |
| macOS UI | `objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-quartz-core`, `block2`, `dispatch2` |
| FFI bindings | `bindgen` (generated at build time from `ghostty.h`) |
| IPC / data | `serde`, `serde_json`, `uuid` |
| Errors / logs | `thiserror`, `tracing`, `tracing-subscriber` (stderr only, §9.1.1) |

### 2.2 Why these
2.2.1 libghostty's embedding API takes an `NSView*` and renders into it with Metal, so we get fonts, ligatures, colours, selection, and link detection for free.
2.2.2 That API is officially "not yet general-purpose / unstable". Mitigation: pin one commit (2.1) and keep all FFI behind one module (§4.2) so an upgrade touches one place.
2.2.3 objc2 gives typed AppKit bindings and `define_class!` for NSView/NSWindow subclasses.

### 2.3 Fallback (only if M0 fails)
2.3.1 Never needed: M0 succeeded (§12, M0). Had libghostty failed to build or link, the plan was `alacritty_terminal` + `portable-pty` in GPUI, replacing only §4 and §5.

---

## 3. User Interface

### 3.1 Window layout
```
╭──────────────────────────────────────────────────────────────────╮
│ ● ● ●          ＋ ┊                                              │  header 44pt (traffic-light zone)
│ ╭──────────────╮ ┊  ~/code/api-server ❯ claude                  │  ← first row and first terminal
│ │ api-server  ◠│ ┊                                              │     line share the same top
│ │ ~/code/api   │ ┊  ✻ Welcome to Claude Code                    │
│ ╰──────────────╯ ┊                                              │
│   web         •  ┊  >                                           │  • yellow = needs input
│   ~/code/web     ┊                                              │
│   docs        •  ┊                                              │  • green  = done
│   ~/notes        ┊                                              │
│                  ┊                                              │
│ ⚙                ┊                                              │
╰──────────────────────────────────────────────────────────────────╯
  sidebar: same font as terminal, bg slightly darker, one left axis (text, gear, traffic lights)
  ┊ = no line; separation is the background shift only · status lives on the right
```
Visual rules: §3.7 (authoritative for look and feel).

### 3.2 Window
3.2.1 Single `NSWindow`, full-size content view, transparent titlebar, standard traffic lights.
3.2.2 Window title = active tab's title.
3.2.5 **Terminal header title**: the 44 pt header row above the terminal pane (the traffic-light zone of §3.1, empty before M11) shows the ACTIVE tab's display title (the sidebar row's
  resolved title, §3.8.1): one line, centred in the pane, vertical centre on the traffic lights' centre line, `type.title` size, colour `text.muted`, middle truncation,
  `surface.terminal` background, no divider, icon or subtitle. Part of the window drag area; ignores mouse clicks (double click keeps the system titlebar behaviour). Follows rename,
  title changes and tab switches without animation and without per-keystroke work (updates only on a title change event, deduplicated). With the sidebar collapsed it keeps the centred
  title and clears the traffic lights. Hidden when the title is empty. No setting.
3.2.3 Window frame saved and restored (§8.1).
3.2.4 Multiple windows: dropped (decision 2026-11-25, §1.2.2). One window only.

### 3.3 Sidebar
3.3.1 Left, default width `SIDEBAR_WIDTH` = 232 pt (§3.7.4), resizable 168–320 pt via an `NSSplitView` divider; width persisted. The `sidebar.width` setting (§4) is the default width: a width the user dragged wins on relaunch while the setting is unchanged since it was saved (`state.json` records the setting's value as `window.config_width`); editing `sidebar.width` makes the new value win, and it also applies live while the app runs.
3.3.2 Collapsible (⌘B, keybind `toggle_sidebar`). When collapsed the terminal fills the window.
3.3.3 Header: no label; a single "＋" button in the traffic-light row (§3.7.5a).
3.3.4 Tab list: a view-based `NSTableView` (drag-reorder support).
3.3.5 Footer: the gear button opens the Settings window (§3.14); its menu also holds View > **Activity** (§3.15).
3.3.6 Background `surface.sidebar` (§3.7.2). Vibrancy is opt-in (`sidebar.vibrancy = true`).

### 3.4 Tab row
3.4.1 Anatomy: the agent mark (§3.8.2), which carries the tab's colour (§3.16.3) and the status (§3.4.5), then the title (single line, truncated with an ellipsis in the middle). A second line appears only when it says something: agent activity while an agent runs (§3.8.3), or a working directory whose name is not already the title (the title equals the folder's name or the printed path, ignoring case). A plain shell sitting in the folder it is named after is one calm line of `ROW_HEIGHT_COMPACT`; compact mode and a hidden path (§3.14) make every root row one line. A spawned tab (§3.9.5) keeps its two lines.
3.4.2 Line 2 (when shown): agent activity, else the working directory, `~`-abbreviated, secondary colour, truncated with a leading ellipsis.
3.4.3 Active row: soft `fill.selected` pill, no accent bar or border (§3.7.5b).
3.4.4 Hover: a close "×" appears on the right.
3.4.5 Status (§7.4, drawn on the mark per §3.7.5d): none / working ring around the mark / needs-input badge / done badge / bell badge on the mark's corner. A sub-agent row (§3.9.1) keeps its status glyph at its right edge.
3.4.6 Number hint: while ⌘ is held, show `1`…`8` badges on the first eight rows and `9` on the last tab
  (⌘9 = last tab, §6.5 — badge and chord always agree); with 10+ tabs the rows between the eighth and the
  last carry no hint.
3.4.7 Context menu: Rename, Duplicate (same cwd), Pin Tab / Unpin Tab (§3.17.3), Detach from Parent (spawned tabs only, §3.9.5), Close, Close Others, Copy Working Directory, Reveal in
  Finder, Color ▸ (§3.16.2).
3.4.8 Inline rename, three entry points that all end in the same code path: double-click on a tab title, the context menu item **Rename**, and ⌘⇧R. The title becomes an editable field
  in place (§3.7.5g); Return commits, Esc cancels, clicking elsewhere commits, an empty string clears the custom title; focus returns to the terminal afterwards. **Verified with real
  AppKit events through the in-process input driver (§11.4), not only by code paths.** (A user found that rename did not work in practice although every code path existed.)
3.4.9 Drag and drop: reorder tabs (within the pinned group or the unpinned group, §3.17.2; among siblings, §3.9.5).

### 3.5 Terminal area
3.5.1 Shows exactly one `TerminalView` (§5), the active tab's.
3.5.2 Inactive tabs' views stay alive (the process keeps running) but are hidden and marked occluded.
3.5.3 When a tab's process exits: show an inline banner "Process exited (code N) — ⏎ restart · ⌘W close". Behaviour is configurable (§8.2): `on_exit = "banner" | "close" | "restart"`.

### 3.6 Theming
3.6.1 All chrome colours derive from the active Ghostty theme (§3.7.2), so the sidebar always matches the terminal.
3.6.2 On appearance change, call `ghostty_app_set_color_scheme` and `ghostty_surface_set_color_scheme`, then recompute tokens.

### 3.7 Design System (v2): clean, minimal, modern, consistent
> Principle: **the sidebar is part of the terminal, not a panel next to it.** It shares the terminal's
> colours, font, and vertical rhythm. Chrome recedes; state is communicated by colour intensity, not by
> boxes, borders, weights, or extra glyphs. Every visual value comes from `src/theme.rs` tokens; no
> hard-coded colours, sizes, or fonts anywhere else. These rules override any conflicting detail in §3.1–3.5.

3.7.1 **Surface**
  - a. One continuous window surface: transparent titlebar, hidden title, `.fullSizeContentView`, `NSWindow.appearance` follows the appearance mode of §3.14.3 (System → macOS; Light /
    Dark → forced aqua / darkAqua), so the chrome and the terminal agree. Window `backgroundColor` = `surface.terminal`.
  - b. No divider line, no vibrancy (opt-in only), no shadows inside the window.
  - c. Sidebar *recedes*: `surface.sidebar` is the terminal bg mixed toward black (dark themes 18% of the way to black; light themes 4%). It never appears lighter than the terminal.
  - d. Flaude's Ghostty defaults file (loaded before the user's config): `window-padding-x = 16`, `window-padding-y = 12`, `window-padding-balance = true`.

3.7.2 **Colour tokens** (derived at runtime from Ghostty `background`, `foreground`, `palette`)
| Token | Value |
|---|---|
| `surface.terminal` | bg |
| `surface.sidebar` | §3.7.1c |
| `text.strong` | fg at 95% (selected row title) |
| `text.normal` | fg, alpha chosen so unselected titles meet WCAG AAA on every row background (≈ 62% on the default themes) |
| `text.muted` | fg, alpha chosen so paths and icons at rest meet WCAG AA (≈ 38%) |
| `text.faint` | fg at 24% (number hints) |
| `fill.hover` | fg at 4% |
| `fill.selected` | fg at 8% (window key) / fg at 5% (window not key) |
| `fill.pressed` | fg at 11% |
| `status.working` | fg at 55% |
| `status.attention` | palette 3 (yellow) |
| `status.done` | palette 2 (green) |
| `status.error` | palette 1 (red) |
| `status.bell` | fg at 38% |
| `tab.hue.<name>` | §3.16.1 (8 muted hues, one per palette slot) |
| `line.guide` | fg at 16% (§3.9.4) |
   - No system accent colour, no system label colours, no pure white/black. Besides status colours (§3.7.2 table), `tab.hue.*` (§3.16) and the `accent` token (the Settings switch track,
     §3.14) there are no hues.

3.7.3 **Typography**: the sidebar uses the **terminal's font family** (Ghostty `font-family`; fallback SF Mono, then system monospaced) so it reads as part of the terminal.
| Token | Spec |
|---|---|
| `type.title` | 12 pt, regular; colour carries the state (`text.normal` → `text.strong`) |
| `type.path` | 11 pt, regular, `text.muted` |
| `type.hint` | 10 pt, regular, `text.faint` |
| `type.banner` | 12 pt, regular, `text.strong` |
   - State is shown by colour, never by switching weight (prevents text from jumping).

3.7.4 **Geometry** (points; 4 pt grid; every value is a named constant in `theme.rs`)
| Constant | Value | Notes |
|---|---|---|
| `SIDEBAR_WIDTH` | 232 | min 168, max 320, persisted |
| `HEADER_HEIGHT` | 44 | traffic-light zone; the `+` button is vertically centred on the traffic lights |
| `CONTENT_TOP` | 44 | first tab row starts here |
| `ALIGN_X` | 20 | **single left axis**: row text, the gear icon, and the traffic lights' left edge all align here |
| `ROW_INSET_X` | 8 | row background inset from the sidebar edges |
| `ROW_PAD_X` | 12 | text inset inside the row (8 + 12 = `ALIGN_X`) |
| `ROW_HEIGHT` | 40 | two lines: title (16 pt line) + path (14 pt line), 5 pt top/bottom |
| `ROW_HEIGHT_COMPACT` | 30 | one line: a tab with nothing to say under its title (§3.4.1), or any tab with `sidebar.compact = true` |
| `ROW_GAP` | 2 | |
| `ROW_RADIUS` | 7 | continuous corners |
| `TRAILING_SLOT` | 16 | right side of the row: `×` on hover, the pin glyph on a pinned tab, the ⌘ number hint; nothing otherwise |
| `DOT` | 6 | status badge diameter |
| `MARK_RING` | 20 | working ring around the agent mark; `MARK_BADGE_OFFSET` = 7 places a badge on the mark's top-right corner |
| `ICON` | 12 | SF Symbols point size (`plus`, `gearshape`); `xmark` 9 |
| `FOOTER_HEIGHT` | 40 | gear icon vertically centred |
   - The terminal's first text line and the first tab row share the same top (`CONTENT_TOP`): the terminal view starts below the header zone, or its top padding is set so the lines
     match. Verify visually.

3.7.5 **Components**
  - a. *Header*: nothing but the traffic lights and a `+` (`text.muted`; hover `fill.hover` 24 pt circle, icon `text.strong`). No label. (M11 added the terminal title of §3.2.5 in the
    terminal pane's part of the row.)
  - b. *Tab row*: background states rest → hover → pressed → selected exactly per tokens; title colour `text.normal` → `text.strong` when selected. Path on line 2 (`~`-abbreviated,
    head-truncated). Title tail-truncated. Labels fill the width up to the trailing slot.
  - c. *Trailing slot*: nothing at rest; `×` (`text.muted`, hover `text.strong` with a 16 pt `fill.pressed` circle) while the row is hovered. While ⌘ is held:
    number hint 1–9. A pinned tab shows a small pin glyph here at rest (§3.17.2).
  - d. *Status*: on the agent mark. Working = a 20 pt ring around the mark with a rotating gap (Core Animation, GPU-composited); attention / done / bell / error = a 6 pt solid badge in its token colour on the mark's top-right corner. Done is never shown on the
    active tab while the app is in front. Sub-agent rows keep their glyph in the right-hand slot.
  - e. *Footer*: a single `gearshape` icon on `ALIGN_X`, `text.muted`.
  - f. *Banners* (exit, config errors): floating pill bottom-centre of the terminal, radius 10, padding 8×12, `fill.selected` over `surface.terminal`, `type.banner`, text-only actions.
  - g. *Inline rename*: in place, same font/size, `fill.pressed` background, no border, no focus ring.
  - h. Native menus/alerts follow the forced window appearance.

3.7.6 **Motion**: hover/selection 120 ms ease-out; insert/remove/reorder 180 ms; collapse 200 ms; spinner 1 s linear. Reduce Motion: no animation; the spinner becomes a static dot.

3.7.7 **State presentation rules** (see also §7.1.3)
  - Exactly one selected row, always equal to `TabStore.active`. No stale hover after scroll, drag, close, or tab switch. Window losing key dims the selection (`fill.selected` key →
    non-key).
  - Clicking a row activates the tab and returns keyboard focus to that tab's terminal; the sidebar never keeps first responder (except during inline rename).
  - The main window accepts mouse-moved events so hover works when it is key (fix for the driver's hover script, BACKLOG item 10).

### 3.8 Agent-aware tabs (title, mark, activity)
> Principle: a tab tells you *which agent*, *what session*, and *what it is doing now*, using the
> existing monochrome tokens. Colour stays reserved for status (§3.7.2) and tab colours (§3.16).

3.8.1 **Title resolution** (first non-empty wins):
  1. `custom_title` (user rename, ⌘⇧R)
  2. agent session title: one field fed by the Claude status line `session_name` (§3.11: the custom name, or the AI-generated title once Claude has one) and by the hook `session_title`
      (§3.8.5: the custom title only, set with `--name` or `/rename`; verified in the official docs, a session you have not named has NO hook title). The newest non-empty value from
      either source wins.
  3. cleaned terminal title while an agent is known (§3.10.3)
  4. working-directory basename
  - Prompt text is never used as a title (it may contain secrets and shows on shared screens).
  - Title is tail-truncated; sanitized (control chars/newlines removed, max 120 chars stored).

3.8.2 **Agent mark**: a monochrome vector drawing in a fixed gutter at the start of every row, filled with the row's themed mark colour: `text.muted` for agents, `text.faint` for plain shells and for sub-agent rows (§3.9.4). The marks are path data in the unit square (`sidebar/marks.rs`, pure and unit-tested) drawn at 12 pt inside the 14 pt glyph slot; no font, SF Symbol or per-agent colour is involved.
| Agent | Mark |
|---|---|
| Claude | a starburst of 12 slightly uneven rounded rays, solid fill |
| Codex | a six-lobed rounded knot: six overlapping rounded loops, even-odd fill |
| Gemini | a four-pointed concave star (sparkle) with curved sides |
| OpenCode | a rounded square frame with a solid square inside it (a terminal block) |
| Aider | a heavy `>` chevron over a short bar |
| Amp | a lightning bolt |
| Prime Agent | a double prime: two downward-tapering, slightly slanted wedges |
| Other known / unknown agent (§3.10) | a solid diamond |
| Shell | the text glyph `❯` (SF Symbol `chevron.right` when the font lacks it) |
  - The gutter exists on **every** row so titles stay vertically aligned across rows: glyph column starts at `ALIGN_X`; title/subtitle start at `ALIGN_X + GLYPH_SLOT + GLYPH_GAP`
    (`GLYPH_SLOT` = 14, `GLYPH_GAP` = 6, constants in `theme.rs`). The traffic lights and gear icon stay on `ALIGN_X`.
  - The mark is the only identity marker: no per-agent colours, no coloured bars. Each known agent is recognisable at a glance by its own drawing; the marks are tested to stay inside the unit square with a margin, to fill 70–100 % of it, to keep their ink between 18 % and 65 % of the square, and to be pairwise distinct.

3.8.3 **Subtitle (second line)** content by state; always `type.path`, `text.muted`, tail-truncated:
| Agent phase | Subtitle |
|---|---|
| Working, last tool known | activity label from the tool name (table below) |
| Working, no tool yet | `Thinking` |
| NeedsInput from `PermissionRequest` | `Permission: <tool_name>` (e.g. `Permission: Bash`) |
| NeedsInput from `Notification` | `Waiting for you` |
| Done / Idle / no agent | working-directory path (`~`-abbreviated, head-truncated) |
   Tool name → label: `Edit`,`MultiEdit`,`Write`,`NotebookEdit` → `Editing`; `Read` → `Reading`;
   `Bash` → `Running command`; `Grep`,`Glob` → `Searching`; `Task` → `Delegating`;
   `WebFetch`,`WebSearch` → `Browsing`; anything else → the tool name itself (sanitized, max 24 chars).
  - Labels carry **no targets** (no file names, commands, or arguments): only the tool name is read from hooks.
  - Setting `sidebar.agent_activity = false` (default true) keeps the subtitle on the path always.
  - Subtitle changes cross-fade (150 ms) and are coalesced like title updates (§7.1.3e).

3.8.4 **Lifecycle**: a tab's `AgentKind` is set by the first `agent.event` and cleared by `SessionEnd` (also resets agent title and activity). Tabs restored from `state.json` start as
  plain shells.

3.8.5 **Data path** (typed fields only; the app never parses raw hook payloads):
  - `flaude-ctl hook` extracts `session_title` and `tool_name` from the hook JSON on stdin and sends them as optional typed fields of `agent.event` (`session_title: Option<String>`,
    `tool_name: Option<String>`), sanitized and length-capped (title 120, tool 40). The raw `payload` is no longer sent (the field stays accepted and ignored for compatibility; protocol
    `v` stays 1, additions are optional).
  - `flaude-proto` reducer/state keeps `agent_kind`, `session_title`, `last_tool`; `SessionEnd` clears them.
  - Without hooks installed, only §3.8.1 steps 3–4 apply; the mark is `❯`.
  - **Automatic install** (decided 2026-11-29): at launch the owner instance (never a guest, §3.17.4) checks Claude Code's `settings.json` (`$CLAUDE_CONFIG_DIR`, else `~/.claude`). When
    `general.install_hooks` is on (default), Claude Code's config directory exists, and any of the twelve Flaude hooks is missing, the missing entries are merged in through the
    `flaude-ctl install-hooks` code (diff-free, timestamped backup, atomic write, a file that is not valid JSON is refused and left untouched) and a notice says so, names the backup
    and tells the user to start a new Claude session (a running session keeps the hooks it started with). Nothing is written when every hook is present (no backup pile-up), when
    the switch is off (Settings ▸ **Install agent hooks**), or when Claude Code has no config directory. Test launches driven by the input driver skip it unless they opt in
    with `FLAUDE_DEBUG_HOOKS_INSTALL`, so no test rig can reach a real `~/.claude`. `flaude-ctl doctor`, run inside a tab, reports why a tab shows no agent activity (tab
    environment, control socket, missing hooks, a live test event); `FLAUDE_LOG_EVENTS=<file>` logs each event's typed fields.

3.8.6 **Acceptance**: (a) Claude event stream with a session title shows the Claude mark + that title; (b) `PreToolUse` with `Edit` shows `Editing`, `Stop` returns to the path; (c)
  `PermissionRequest` with `Bash` shows `Permission: Bash`; (d) a rename overrides the agent title; (e) titles of all rows share the same left edge; (f) `SessionEnd` reverts the row to
  a plain shell; (g) no new colours, `make check` passes, idle CPU unchanged.

### 3.9 Sub-agents in the sidebar
> Principle: when an agent delegates work to other agents, the sidebar shows that work as part of the
> parent tab, using the same monochrome rows and status dots. No new hues, no new chrome.

3.9.1 **Two kinds of child**
  - **In-process sub-agents** (Claude Code's Task tool, Codex sub-agents): no terminal of their own. Shown as compact **child rows** under the parent tab while they run (phase 1).
  - **Spawned tabs** (an agent runs `flaude-ctl tab new` from inside its tab): real tabs, shown nested under the tab that created them (phase 2, §3.9.5).

3.9.2 **Data path (phase 1)**
  - Hooks `SubagentStart` and `SubagentStop` (Claude and Codex; verified against the official docs 2026-11-23: both carry `agent_id` (the sub-agent's unique id) and `agent_type` (its
    name: `general-purpose`, `Explore`, `Plan`, a custom agent name). `SubagentStart` fires again when a known sub-agent resumes (same `agent_id`): the child restarts, it is not
    duplicated. Claude also fires `SubagentStop` for its internal agents (prompt suggestions, `/btw`) with an empty or session-level `agent_type`; such a child shows `Sub-agent · Done`
    and goes away like any other. Re-verify against a real captured payload before changing this section.
  - Hook events fired *inside* a sub-agent (`PreToolUse`, `PostToolUse`, `PermissionRequest`, …) carry the sub-agent's `agent_id` on Claude; those update the child row's activity, not
    the parent's. Codex documents `agent_id` only on `SubagentStart` / `SubagentStop`, so a Codex child row shows `Thinking` until it finishes; a captured Codex tool event carrying
    `agent_id` is routed the same way.
  - `flaude-ctl hook` extracts `agent_id` (cap 64) and `agent_type` (cap 40) like the other typed fields (sanitized, no raw payload). `agent.event` gains optional `agent_id` /
    `agent_type`; protocol `v` stays 1.
  - `flaude-ctl install-hooks claude` adds `SubagentStart` (Claude only: there is no Codex installer, §1.2.7). Idempotent; `uninstall-hooks claude` removes it.
  - Reducer state per tab: ordered list of `SubAgent { id, kind, phase, last_tool }`. `SubagentStart` adds, `SubagentStop` marks done; events with an `agent_id` route to that child;
    events without go to the parent. Unknown `agent_id` on a non-start event creates the child lazily. Max 8 children kept per tab.

3.9.3 **Lifecycle (no polling)**
  - A finished child shows the done dot, then is removed by a one-shot deadline 3 s later (cancelled and rescheduled by newer events, same mechanism as the Working→Done debounce).
  - Parent `SessionEnd` or tab close removes all its children immediately. Parent `Stop` removes the children that are NOT still listed in the Stop event's `background_tasks` as running
    sub-agents (§3.12); children that are still running stay until their own `SubagentStop`, or until a later `Stop` with an empty list, or `SessionEnd`. When the Stop event carries no
    `background_tasks` field (older Claude versions, Codex) it removes all children.
  - Restored tabs (state.json) never have children.

3.9.4 **Visual** (geometry is authoritative; mock: claude.ai/artifact/Fi8pSXrXJdRoeUwsQfENTd; all values are named constants in `theme.rs`; sidebar width 232)
  - **Axes** (x in points from the sidebar's left edge): root glyph column starts at `ALIGN_X` = 20 (glyph centre 27); root text axis 40; **guide** x = 27.5 (parent glyph centre);
    **nested pill edge** `NEST_PILL_X` = 30 (list inset 8 + `NEST_INDENT` 22); nested glyph slot starts at 38 (pill + `NEST_PAD_X` 8); **nested text axis** 58; **status axis** x = 204
    (slot centre), identical on every row, root or nested.
  - **Heights**: root row 40; spawned-tab row 40; sub-agent row 40 (the same as a spawned tab: one display for every nested agent, owner decision 2026-12-02); `+N more` row `ROW_HEIGHT_MORE` = 26; row gap 2; radius 7. The first-line centre is y = 13 inside every row type, so elbows and status
    always align across types.
  - **Guide**: a 1 device-pixel line in `line.guide` (fg at 16%), vertical at the parent's glyph centre, starting 21 pt below the parent row's top (just under the glyph) and running to
    the last child's first-line centre; each child gets an elbow (corner radius 4) ending at its pill edge (x = 30); non-last children continue the vertical past their elbow. It is the
    only line in the app. Root rows never draw one.
  - **Child row anatomy** (both kinds): `[elbow] [glyph slot 14] [gap 6] [title(+subtitle)] [status slot 16]`. Sub-agent glyph = the parent agent's vector mark (§3.8.2) in `text.faint`; spawned tab
    keeps its own agent mark. Sub-agent content is two lines like a spawned tab's: the first is `<agent type>` (`text.normal`, 12 pt title), the second the activity (`text.muted`, 11 pt, absent
    while idle), each tail-truncated. Spawned-tab content: exactly a root row (title 12 pt + path/activity line). The `+N more` row stays one line (26 pt, `text.faint`).
  - **States**: rest transparent; hover `fill.hover` pill (from x = 30); selected `fill.selected` pill; the guide never changes colour with state. A sub-agent row is not selectable;
    clicking it selects the parent tab.
  - **Overflow**: more than 4 running sub-agents shows 3 rows plus a `+N more` row (same anatomy, `text.faint`).
  - **Motion**: child insert/remove 180 ms (the guide grows/shrinks with the rows); Reduce Motion: no animation.
  - **Pure layout**: row frames and guide paths come from ONE pure function (`sidebar::layout`) over the tab/child tree; AppKit views only draw its output. Unit tests assert every axis
    above, the 13 pt first-line centre, that elbows end exactly at x = 30 and the status axis is shared, for trees with 0..8 children, mixed kinds, and a collapsed/overflow tree.
  - Setting `sidebar.show_subagents` (default true); false hides child rows (the parent status still reflects them).
  - Light themes use the same geometry; `line.guide` stays fg at 16%.

3.9.5 **Spawned tabs (milestone M9)**: when an agent (or any script) running inside a tab opens another tab with `flaude-ctl tab new`, the new tab is nested under the tab that created
  it. It is a real tab (own terminal), not a sub-agent row.
  - **Creating**: `flaude-ctl tab new [--cwd DIR] [--title T] [--run CMD] [--parent ID | --no-parent]`.
      - Parent: inside a Flaude tab the caller's `FLAUDE_TAB_ID` is sent as `parent_tab_id`; `--parent ID` names a parent explicitly; `--no-parent` (or running outside Flaude) creates a
        top-level tab. An unknown parent id creates a top-level tab and is not an error.
      - Default `--cwd` for a spawned tab is the parent's current working directory.
      - `--run CMD` starts a command in the new tab's login shell as if typed and submitted: it is passed through libghostty's surface `initial_input` (command + newline), so the shell,
        its environment and job control behave exactly as when the user types it. Limit: 4 KiB, no control characters at all (tab included: delivered as terminal
        input, a tab triggers shell completion mid-line and changes the command Enter runs); longer or invalid input is refused with a clear error.
        Any process of the same user that can reach the owner-only socket can already type into the user's shells; `--run` adds no new privilege, and the README states this.
      - The new tab's shell gets `FLAUDE_PARENT_TAB_ID=<parent id>` in addition to the usual variables.
      - The reply to `tab.new` is the new tab's `TabInfo` (now with `parent_id`), so scripts can address it.
  - **Depth**: one level only. If the creating tab is itself nested, the new tab attaches to that tab's parent (the top-level ancestor), appended after the existing children.
  - **Model**: `Tab.parent: Option<TabId>`; `TabStore` keeps top-level order plus per-parent child order, so the sidebar order is: root, its spawned tabs in creation order, its
    sub-agent rows (§3.9.1, ephemeral, always last), then the next root. Sidebar order is also the order for ⌘1..⌘9, ⌃Tab / ⌘⇧], and the ⌘ number hints: every real tab counts, nested or
    not.
  - **Visual**: exactly the nested-row anatomy of §3.9.4 with a 40 pt row (title + path/activity line, glyph gutter, status slot), guide line and elbow into the row's first-line centre,
    pill from x = 30, selected pill `fill.selected`, hover `fill.hover`, close `×` on hover. The mock's "spawned tab" row is the reference.
  - **Closing**: closing the parent does not close its spawned tabs; they become top-level tabs at the parent's position, in their existing order. Closing a spawned tab removes only it.
    Closing the last tab opens a fresh top-level tab (as before).
  - **Reordering**: ⌘⌥↑/↓ and dragging move a tab among its siblings only; moving a top-level tab moves it together with its spawned tabs. A spawned tab cannot be dropped at top level
    by dragging; the tab context menu gains **Detach from Parent** (promotes it to top level, placed right after its former parent) and spawned tabs show no extra chrome beyond the
    guide.
  - **Persistence**: `state.json` stores `parent_id` per tab (optional field, `version` stays 1). On restore a tab is nested only if its parent was also restored; otherwise it is top
    level.
  - **Detection and hooks**: a spawned tab behaves like any tab (agent detection, hooks, status, notifications, Dock badge). Nothing rolls up to the parent row; each real tab shows its
    own status.
  - **Protocol**: `tab.new {cwd?, title?, parent_tab_id?, run?}` (additive, `v` stays 1); `TabInfo` gains optional `parent_id`; `tab.list` reports it.

3.9.6 **Acceptance** (a) `SubagentStart` for `Explore` adds a child row under the right tab and nothing under other tabs; (b) `PreToolUse` with that `agent_id` and `Grep` shows `Explore
  · Searching` on the child, parent unchanged; (c) `SubagentStop` → green dot, row removed ~3 s later; (d) parent `Stop`/`SessionEnd` clears all children; (e) six overlapping sub-agents
  show 3 + `+N more` and recover correctly as they stop; (f) clicking a child selects the parent; (g) `sidebar.show_subagents = false` hides them; (h) M9 (§3.9.5): a `tab new` issued
  inside tab A nests under A, survives restart, promotes to top level when A closes; (i) no new colours, `make check` passes, idle CPU < 1% with 10 tabs and 5 active sub-agents.

### 3.10 Auto-detected agents (zero setup)
> Principle: starting `claude`, `codex` (or another known agent CLI) in a tab makes the tab look like an
> agent tab at once, with no hooks installed. Hooks (§3.8, §3.9, §7.5) only add richer live data.

3.10.1 **What gets populated without hooks**: the agent mark (§3.8.2), the title (§3.10.3), and the path subtitle. Live activity, sub-agent rows, and working / needs-input status still
  need hooks; the README says so. When the agent exits, the tab reverts to a plain shell tab within 500 ms.

3.10.2 **Detection (event-driven, no polling)**
  - **Triggers**: `SET_TITLE` / `SET_TAB_TITLE`, `COMMAND_FINISHED`, `PWD`, `SHELL_READY`, tab activation, and surface creation. Triggers for one tab are coalesced into one check per
    150 ms (a one-shot deadline).
  - **Check**: `ghostty_surface_foreground_pid` gives the foreground process of the tab's pty. Read its executable path (`proc_pidpath`: the *resolved* file) and its argv (`sysctl`
    `KERN_PROCARGS2`: the path *as invoked* with symlinks kept, then `argv[0]…`). Any failure (process gone, no permission, a zombie) means "no agent". All unsafe calls live in one
    small module with `// SAFETY:` comments. (`ps`-style `comm` is not used: it is cut to 16 characters and the program can rewrite it.)
  - **Classification** is one pure function `classify(exe_path, invoked_path, argv) -> Option<AgentKind>`, case-insensitive:
      - exact basename match of the invoked executable path, of `argv[0]`, or of the resolved executable, against the known names; native installs whose binary is not named after the
        agent match directory markers of the executable path (`/claude/versions/`, `/.local/share/claude/`, `/.claude/local/`: the Claude Code native install runs a version-numbered
        file behind the `~/.local/bin/claude` symlink, with `argv[0]` = `claude`);
      - when the executable is a known interpreter (`node`, `bun`, `deno`, `python*`, `ruby`, and the shells `sh`/`bash`/`zsh`/`dash`/`ksh`, which is how a `#!` wrapper script is
        launched), exact basename of the first non-flag argument (the script, e.g. `/opt/homebrew/bin/gemini` behind a node shebang), and package-path markers matched as whole path
        components: `@anthropic-ai/claude-code`, `claude-code`, `@openai/codex`, `@google/gemini-cli`, `gemini-cli`;
      - Built-in names: `claude` → Claude; `codex` → Codex; `gemini` → Gemini; `opencode` → OpenCode; `aider` → Aider; `amp` → Amp. Each draws its own mark (§3.8.2); any other name is
        `Other` (the generic diamond). Names must match exactly: `vim claude.md`, `less claude.md`, `grep claude`, `claude-notes` must NOT match.
  - **Coalescing**: a trigger for a tab without a pending deadline checks at once and arms a one-shot 150 ms deadline; triggers arriving before it fires are folded into it (so a
    spinner-driven title stream costs one check per 150 ms, and a single trigger costs no wait).
  - **Stale titles**: when the detected agent goes away (exit, or a check finds a plain program) the terminal title it set is forgotten and the row shows the working-directory basename
    until a new title arrives (the shell's own prompt title, if any, then applies as for any shell tab).
  - **Exit**: a GCD process source (`DISPATCH_SOURCE_TYPE_PROC`, `DISPATCH_PROC_EXIT`) on the detected pid, one per detected tab, on a background queue that posts to the main queue. On
    exit: cancel the source, clear the detection, and — whenever the tab still records that pid — end the tab's hook-derived state as a `SessionEnd` would (§3.8.4: a killed or
    crashed agent leaves no stuck Working / NeedsInput row or sub-agent rows), then run a fresh check (a shell is usually the foreground again). A late exit notification for a
    replaced agent (a newer pid was detected meanwhile) is ignored and leaves the newer state alone. The shell exiting (§3.5.3) ends the hook state the same way. No timers, no polling. Real process shapes are confirmed read-only
    (`command -v claude`, `ls -l`, `ps -axo pid,comm,args`); tests and agents never start the real `claude` / `codex` binaries.

3.10.3 **Title for an agent tab**: the agent's terminal title, cleaned by a pure function: strip leading status glyphs (`✳ ✻ ✽ ✶ ⏺ ● ○ ◐ ·` and the braille block U+2800–U+28FF) and
  surrounding whitespace; titles that are only a generic name (`Claude Code`, `claude`, `Codex`, `codex`, `Gemini CLI`, `gemini`, `opencode`, `aider`, `amp`) or only a bare version
  number (`^\d+(\.\d+){1,3}$`, e.g. `2.1.330`) count as empty. Empty falls back to the working-directory basename. Reality check (community reports, to be calibrated with real captures,
  §3.13): recent Claude Code versions mostly emit a static `Claude Code` title with a spinner glyph prefix re-sent on every spinner tick, so this source rarely yields a useful title;
  the churn is absorbed (a change that only alters the stripped prefix produces no update). The tab title therefore comes mainly from §3.11 / §3.8.5. Precedence: §3.8.1.

3.10.4 **Merging with hooks**: the displayed agent kind is the hook-reported kind while a hook session is active, otherwise the detected kind. Hook `SessionEnd` clears hook data; a
  still-running agent stays detected. Process exit clears the detected kind and, when the tab still records that process, the hook data too (§3.10.2). A user rename always wins.

3.10.5 **Setting**: `sidebar.detect_agents` (default true). False disables detection; hooks still work.

3.10.6 **Acceptance** (a) a fake `claude` script (executable named `claude` in a temp dir, prints title escape sequences such as `ESC ] 0 ; ✳ Claude Code BEL` then `ESC ] 0 ; ⠂ Fix
  flaky tests BEL`, then sleeps) shows the Claude mark and the title "Fix flaky tests" within 500 ms of starting; (b) when it exits the tab shows `❯` and the working-directory basename within 500
  ms (measured: 53 ms), after which the shell's own prompt title, if any, applies as for any shell tab; (c) a fake `codex` shows the Codex knot; a fake `gemini` shows the Gemini sparkle; `vim` and `less
  claude.md` stay `❯`; (d) the classifier unit tests cover at least 20 argv/exe shapes including interpreter-launched scripts, native-install paths, and the negatives above; (e) a hook
  `session_title` overrides the terminal title; a rename overrides both; (f) `sidebar.detect_agents = false` disables it live; (g) idle CPU < 1% with 10 tabs and 3 detected agents (no
  timers beyond one-shot deadlines); (h) `make check` passes, no new colours.

### 3.11 Session title from the Claude status line (opt-in bridge)
> Principle: the AI-generated session title only reaches third parties through Claude Code's status line command,
> not through hooks (official docs: `session_name` in the status line JSON; hooks carry only a custom
> `session_title`). Flaude provides a bridge that never changes what the user's own status line shows.

3.11.1 **Source (official, verified)**: Claude Code runs the configured `statusLine` command with a JSON object on stdin at session start (including resume), after each assistant
  message, `/compact` and similar, debounced at 300 ms. The object includes `session_id`, `session_name` (the custom name set with `--name` or `/rename`, otherwise the AI-generated
  title once it exists), `cwd`, `model`, `version`. The command's stdout is shown as the status line. Docs: https://code.claude.com/docs/en/statusline.md.

3.11.2 **`flaude-ctl statusline`** (the command Claude runs): reads stdin (size-capped), extracts only typed fields (`session_id`, `session_name`, model display name; sanitized,
  `session_name` capped at 120 chars), sends them to the app as one `session.info` request (fire-and-forget, 300 ms budget, never fails the status line), then **chains**: if a wrapped
  command is configured it runs that command with the same stdin and prints its stdout and exit status unchanged; otherwise it prints nothing. Without `FLAUDE_SOCKET` / `FLAUDE_TAB_ID`
  in the environment it only chains. It must never print anything of its own to stdout. Constants: stdin is capped at 512 KiB with a 1 s read budget; `session.info` waits for the app's
  acknowledgement but never longer than 300 ms.

3.11.3 **Install**: `flaude-ctl install-statusline [--dry-run] [--settings <path>]` (explicit user action only, same safety rules as hooks: diff preview, timestamped backup, atomic
  write, idempotent, creates the file if missing, refuses invalid JSON). `statusLine` is a single slot per settings scope, so:
  - if no `statusLine` exists: set `{"type":"command","command":"<flaude-ctl> statusline"}`;
  - if the user already has `{"type":"command","command":"X", ...}`: replace the command with a guard that runs `<flaude-ctl> statusline --chain-b64 <base64 of X>` when the binary is
    executable and `X` otherwise, keeping every other field (for example `refreshInterval`, `padding`) untouched; the original command is recoverable from the argument;
  - if it is already ours: no change; if it is some other `type`, refuse with a clear message.
  `flaude-ctl uninstall-statusline` restores the original command exactly (or removes the field if there was none).
  The file is re-rendered in the installer's canonical pretty-print; the exact original bytes are in the
  `.bak-<timestamp>` backup. **Robustness requirement**: the installed command must keep the user's own status
  line working if `flaude-ctl` is missing (app moved or deleted): it runs the original command directly when the
  binary is not executable. Project-level `statusLine` overrides user-level; the README states that the bridge only
  applies where the user-level one is in effect. The setup alert menu item (§7.6/M5) lists these commands too.

3.11.4 **Protocol**: new request `session.info {tab_id, agent, session_id?, session_name?, model?}` (all optional but `tab_id`; protocol `v` stays 1). The app applies `session_name` to
  the agent-title field of §3.8.1 (newest non-empty wins across BOTH sources, hook `session_title` and status-line `session_name`; identical values are dropped by the store; no extra
  queue, because Claude Code already debounces the status line at 300 ms). The agent mark becomes Claude if not already known. A `SessionStart` without a title keeps the current title.

3.11.5 **Acceptance**: (a) with a fake status-line JSON `{"session_id":"s1","session_name":"Auth refactor"}` fed to `flaude-ctl statusline` inside a tab, the tab title becomes "Auth
  refactor"; (b) with an original command that echoes `hello` the bridge prints exactly `hello` and the same exit code; (c) install on an empty file, on a file with an existing
  `statusLine` (extra fields preserved), on an already installed file (no change), then uninstall (byte-for-byte original structure); (d) invalid JSON and non-`command` types are
  refused; (e) outside Flaude it only chains and exits 0; (f) a rename overrides the title; (g) `make check` passes.

### 3.12 Background-aware status
> Principle: "done" must not show while the agent still has background work running (official docs: the Stop
> event carries `background_tasks` and `session_crons` "to distinguish 'session is done' from 'session is
> paused waiting for background work'").

3.12.1 `flaude-ctl hook` extracts from `Stop` and `SubagentStop` input only counts and types, never free text: `background: [{type, agent_type?}]` (at most 8 entries; `type` from
  `background_tasks[].type`, `agent_type` from sub-agent entries; sanitized, capped at 40 chars) and `crons: n` (the number of `session_crons`). `description`, `command`, `prompt` and
  similar fields are never read or sent. Typed optional additions to `agent.event`; protocol `v` stays 1.
3.12.2 Reducer: `Stop` with a `background` list that lists at least one running `subagent` task keeps the phase `Working` (no Done, no debounce to Done); the parent subtitle reads
  `Background: <type>` (for example `Background: subagent`, or the count when mixed: `Background: 3 tasks`). Other task types (`shell`, `monitor`, …) are long-lived and never hold the
  turn: a list without a running sub-agent ends it exactly like an empty list (the tab becomes Done / Idle through the debounce and the list is not shown), and so does a `Stop` or
  `SubagentStop` that lists no running sub-agent, or `SessionEnd`. Recurring `crons` do not keep the tab Working (they are scheduled, not running) and no subtitle is shown for them (a
  `Scheduled` subtitle is a possible follow-up). A missing `background` field behaves as an empty list (old behaviour).
3.12.3 Children (§3.9): sub-agents listed as running in `background` stay as child rows after the parent `Stop`. `background_tasks` entries carry no `agent_id`, so matching is by
  `agent_type`: for every `subagent` entry one still-running child of that type is kept (newest first, per-type count); finished and unlisted children go.
3.12.4 `PostToolUseFailure` with `is_interrupt = true` is treated as an interrupt: the tab's phase becomes Idle, its sub-agent rows clear, the session title is kept, and the next
  activity event sets Working again. Reason (official docs, hooks.md): `Stop` does not run after a user interrupt, and cancelling a running tool does not fire `PostToolUseFailure`
  either. What arrives on Esc is unconfirmed; the manual test records the observed hook sequence for Esc and a cancelled tool so the reducer can be corrected from facts.
3.12.5 Acceptance: Stop with `background:[{type:"subagent",agent_type:"Explore"}]` leaves the tab Working and the child row in place; a later Stop with `background:[]` shows Done
  (a tab that is not being viewed, §7.7.2) and clears children; a Stop listing only `shell` tasks shows Done the same way; free-text fields in the input never appear in the app; old Stop events without the
  field behave as before; unit tests for the reducer cases; `make check` passes.

### 3.13 Hook-free working/idle hint from the terminal title (experimental, off by default)
> Principle: without hooks, a working agent could still be recognised from its own title spinner. This is
> community-reported behaviour, not documented, so it ships OFF until calibrated against a real capture.

3.13.1 Setting `sidebar.title_status` (default **false**). When true, and only for a tab with a detected agent and NO active hook session: a terminal title whose first character is in
  the braille block (U+2800–U+28FF) means `Working`; a title beginning with `✳` (or no status glyph) means idle. Hook data always wins when present. The hint drives the tab status as
  well as the subtitle: Working shows the spinner mark and the `Thinking` subtitle, and returns to Idle (never Done) when the glyph goes. The pure rule is `title_status_hint(raw) ->
  Option<AgentPhase>` (`None` = no glyph).
3.13.2 Calibration aid: `FLAUDE_LOG_TITLES=<file>` (debug and release) appends one line per raw terminal-title change for the tab (`timestamp<TAB>tab_id<TAB>escaped raw title`), so a
  real Claude Code session can be captured and the rule above confirmed or corrected before the default is changed. No other data is logged.
3.13.3 Acceptance: unit tests of the pure rule with spinner-prefixed, `✳`, generic and version-number titles; a fake agent script emitting `⠋ …` titles then `✳ …` shows Working then
  idle only when the setting is on; the log aid records raw titles; `make check` passes.

### 3.14 Settings window
> Principle: the settings someone changes often live in a small native window styled like the rest of the app;
> everything else stays in `config.toml`. No setting exists in two places that can disagree.

3.14.1 **Opening**: ⌘, (Flaude menu **Settings…**), the sidebar gear, and the gear menu entry **Settings…**. One window, reused; not a sheet. Closing it (⌘W, Esc, close button) never
  quits the app. It follows the app appearance and tokens (§3.7): window background = `surface.terminal`, labels in the sidebar font at `type.title` / `type.path`, section headings
  `text.muted`, controls native AppKit with the forced window appearance, no boxes or divider lines, 4 pt grid spacing, fixed width 520 pt, height from content, left axis `ALIGN_X` = 20
  (same as the sidebar).
3.14.2 **Sections and controls** (trimmed to what people change; every control writes through to `config.toml` immediately; no Apply button; the whole window fits without scrolling, 4
  groups, 9 rows):
  - **Appearance**: Mode (segmented control **System / Light / Dark**); **Light theme** and **Dark theme** (two pop-up buttons, ALWAYS shown, filled from the theme names in the bundled
    Ghostty `themes` directory and the user's theme catalogue, sorted, showing the currently effective theme of each side). There is no "Custom themes" switch. Changes apply live to
    terminal, sidebar and window.
  - **Sidebar**: compact rows (switch), show path (switch), tab colors (switch, §3.16.4).
  - **Claude Code**: **Install agent hooks** (switch, `general.install_hooks`, §3.8.5).
  - **Tabs**: **Reopen tabs on launch** (switch, `restore_tabs`, semantics in §3.17.5), **Confirm closing a busy tab** (switch, `confirm_close_busy`, §7.2.3).
  - **Notifications**: enabled (switch).
  - **Footer buttons** (no section heading): **Open config file**, **Set Up Agent Status…** (the existing alert with the hook and status-line commands; no installs happen from this
    window, §7.6 safety rules stay).
  - Everything else stays config-only (§8.2) and keeps working exactly as configured; the Activity panel stays a menu command (⌘⌥M, gear menu **Activity…**).
3.14.3 **Appearance semantics**: Mode **System** follows macOS; **Light** / **Dark** force the app appearance (`NSApp.appearance`) and call `ghostty_app_set_color_scheme` (and each
  surface) so Ghostty selects the matching `light:` / `dark:` theme. The window/sidebar tokens recompute from the active theme. **The mode switch must visibly change the terminal**,
  therefore Flaude resolves a distinct light and dark theme:
  1. an explicit `light_theme` / `dark_theme` in `config.toml` (written by the pop-ups) wins for its side;
  2. else the side comes from the user's Ghostty `theme = light:A,dark:B` pair when A and B differ;
  3. else (a single theme X, the same theme on both sides, or no theme at all) the DARK side keeps X (or **Catppuccin Mocha** when there is no theme) and the LIGHT side defaults to
      **Catppuccin Latte**.
  The pop-ups show the resolved names. Choosing a theme in a pop-up writes only that side's key.
3.14.4 **Config keys** (all optional): `[appearance] mode = "system" | "light" | "dark"` ("system"), `light_theme = "<name>"`, `dark_theme = "<name>"` (both unset by default; see 3.14.3
  for resolution). `custom_themes` is obsolete: a file that still contains it keeps loading, the key is ignored and never rewritten. The resolved pair is written by Flaude's final
  override layer (the same file that resets `title`, §4.3.2d) as `theme = light:<L>,dark:<D>` after the user's Ghostty files; the user's Ghostty files are never edited. All other
  controls map to the existing keys of §8.2.
3.14.5 **Writing the config safely**: edits use an in-place TOML editor that preserves the user's comments, key order and unknown keys; the write is atomic (temp file + rename); a
  missing file is created with only the changed keys. The existing file watcher reloads the config; the window reflects the reloaded value without flicker and without a feedback loop (a
  change made by the window must not re-trigger a visible refresh of itself). An invalid existing file is never overwritten: the window shows a short message with **Open config file**
  and the controls are disabled.
3.14.6 **Acceptance**: (a) ⌘, and the gear open the window, a second ⌘, focuses it; (b) flipping Mode to Dark and Light changes `NSApp.appearance`, the Ghostty color scheme AND the
  terminal background, also when the user's Ghostty config uses the same theme for light and dark (rule 3.14.3.3), verified by `expect-theme-bg`; (c) picking a Light or Dark theme in
  the pop-ups recolors terminal and sidebar live and survives a restart; (d) each switch changes the matching behaviour live (compact rows, subtitles) and the value in `config.toml`;
  (e) comments and unknown keys in an existing `config.toml` survive every write (byte-compare of untouched lines); (f) an invalid config disables the controls and is not modified; (g)
  Esc/⌘W closes the window, quitting is unaffected; (h) the window passes the design checks of §3.7 (alignment axis, tokens only, light and dark screenshots); (i) `make check` passes.

### 3.15 Activity panel (resource use)
> Principle: answer "how much is Flaude costing my machine right now?" on demand, without costing anything while
> nobody is looking.

3.15.1 **Opening**: View > **Activity** (⌘⌥M) and the gear menu **Activity…**. A small floating panel (utility window, not modal), 360 pt wide, tokens and fonts as in §3.14, closing it
  stops all sampling.
3.15.2 **Content** (refreshed once per second while the panel is visible, nothing while it is closed or the app is in the background):
  - **Flaude app**: CPU % (of one core, like Activity Monitor; 100% = one full core) and memory (physical footprint), plus the number of threads.
  - **Per tab**: one row per real tab in sidebar order (nested tabs indented as in the sidebar): tab title, CPU % and memory summed over the tab's whole process tree (its shell and
    every descendant, for example `claude` and the tools it runs). The tab's root is found by walking up from the foreground pid to the child of Flaude's pid.
  - **Total**: app plus all tab trees. A row whose tree cannot be read shows an em dash.
3.15.3 **Implementation rules**: CPU % comes from the delta of cumulative CPU time between two samples (`proc_pidinfo` task info or `proc_pid_rusage`) divided by the wall-clock delta,
  in one pure tested function; memory from `proc_pid_rusage` `ri_phys_footprint`; process trees from `proc_listpids` with `PROC_PPID_ONLY`. Sampling runs on a background queue and posts
  a typed snapshot to the main queue; no timer exists while the panel is closed (create it on open, cancel on close); sampling cost itself stays under 0.5% CPU with 20 tabs.
3.15.4 **Acceptance**: (a) the panel opens and closes via menu, shortcut and gear; (b) with a fake busy process in a tab (`yes > /dev/null`) that tab's row shows high CPU and the total
  rises, and drops after the process is killed; (c) memory of a tab that allocates a known amount (for example a shell running a 200 MB allocation) rises by about that amount; (d)
  nothing samples while the panel is closed (verified by counting sampler invocations); (e) the pure CPU/percentage and tree-summing functions are unit tested with fixtures (including a
  process that exits between samples and pid reuse); (f) idle CPU of the app with the panel open and 20 tabs is under 1%; (g) `make check`.

---

### 3.16 Tab colours (milestone M12)
> Principle: with several projects open, each tab should be recognisable at a glance without shouting. The colour is
> a quiet accent, never a theme of its own.

3.16.1 **Palette**: 8 hues (red, orange, yellow, green, teal, blue, purple, pink) defined as tokens in `theme.rs` (`tab.hue.<name>`), each derived per colour scheme (light / dark) from
  fixed hue angles, chroma and lightness chosen so every hue has the same visual weight and stays inside the muted range of the active theme (blended toward `surface.sidebar`; no neon).
  There is no per-tab free colour picker.
3.16.2 **Assignment**: a new top-level tab gets the first palette slot not used by an open tab (round-robin when all are used), so neighbours differ. A spawned tab (§3.9.5) takes its
  parent's hue (a group reads as one project). The user can override through the context menu **Color ▸** (8 swatches, plus **Automatic**). The choice is persisted (`color` in
  `state.json`, §8.1) and survives restore.
3.16.3 **Where it shows** (all driven from the store, no per-view state): (a) the row's agent mark (§3.8.2) is drawn in the hue (muted at about 60 % saturation, so a row stays calm); (b) no row is tinted and no edge bar is drawn: the selected and hover fills of §3.7 are the only row backgrounds; (c) a 6 pt dot of the hue before the title in the terminal header (§3.2.5). Sub-agent rows (§3.9.1) keep the faint parent mark. Both schemes must keep the mark visible on the sidebar and the title text at WCAG AA contrast on every row state.
3.16.4 **Setting**: `[sidebar] tab_colors = true` (default). Off removes (a) and (c) (marks go back to muted for agents and faint for shells) and the menu entry; stored colours are kept. Exposed as a switch in Settings, group **Sidebar** (so the
  group has three rows).
3.16.5 **Acceptance**: (a) five new tabs get five different hues, in both Light and Dark; (b) a spawned tab shares its parent's hue; (c) **Color ▸** changes the row and header dot live
  and survives restart; (d) `tab_colors = false` hides all three accents live; (e) hue assignment and the palette-to-colour derivation are pure functions with unit tests; (f) light and
  dark screenshots show every hue and pass the contrast check; (g) idle CPU unchanged.

### 3.17 Pinned tabs and instance ownership (milestone M12)
> Principle: a pinned tab is a bookmark for a directory, not for a process. It is cheap to keep and always there
> when Flaude starts; it never keeps an agent running behind your back.

3.17.1 **Model**: `Tab.pinned: bool` and, for a pinned tab, `pin_cwd` (the directory it returns to). Pinning stores the tab's current cwd as `pin_cwd`; pinning again later updates it. A
  pinned tab keeps its custom title and colour. The shell and anything running in it are NOT preserved: after a relaunch a pinned tab is a fresh login shell in `pin_cwd` (falling back
  to `$HOME` when missing). No agent is ever relaunched.
3.17.2 **Placement**: pinned tabs form one group at the top of the sidebar, in their own order, separated from the rest by one hairline divider (the same token as the group rules in
  §3.7, no heading). A pinned row has the same anatomy as a normal row plus a small pin glyph in the close-button slot (the close × still appears on hover). A spawned tab (§3.9.5) never
  nests under a pinned parent as a pinned tab; its pin state is independent and pinning it detaches it from the parent. Reordering works inside the pinned group and inside the rest,
  never across the divider (pin / unpin is the only way to cross). ⌘1..9, ⌃Tab and the number hints follow the flattened visual order.
3.17.3 **Commands**: context menu **Pin Tab** / **Unpin Tab**, menu bar Shell ▸ **Pin Tab** (⌘⌥P), `flaude-ctl tab pin <id>` and `tab unpin <id>` (the id defaults to `FLAUDE_TAB_ID`),
  `pinned` in `TabInfo`. Closing a pinned tab asks nothing extra and removes the pin with the tab (⌘W behaves as for any tab; the busy-process confirmation of §7.2.3 still applies). **Close
  Others** (§3.4.7) never closes pinned tabs: the bookmarks survive a bulk close, and the busy-process
  confirmation counts only the tabs it would actually close. A
  pinned tab can be renamed like any other.
3.17.4 **Instance ownership**: only one running Flaude, the **owner**, restores and saves the session. At start-up each instance tries to take an exclusive advisory lock (`flock(LOCK_EX
  | LOCK_NB)`) on `instance.lock` in the state directory and keeps the file descriptor for its whole life; the kernel releases it on exit or crash, so there is no stale-lock handling.
  The instance that gets the lock is the owner: it restores the saved tabs, pinned tabs included, and writes `state.json`. An instance that does not get the lock is a **guest**: it
  opens one fresh tab, restores nothing, never reads or writes `state.json`, and pins made in a guest last only for that run. When the owner quits, a running guest does not take over
  (the next launch becomes the owner). This also fixes two instances overwriting the same `state.json`. A guest's window title gets no marker; the first line of its log says it is a
  guest.
3.17.5 **Restore rules** (owner only): pinned tabs are ALWAYS restored (fresh shell in `pin_cwd`), whatever `restore_tabs` says. The unpinned tabs are restored only when `restore_tabs =
  true` (§8.2, default true; Settings, group **Tabs**, switch **Reopen tabs on launch**). With `restore_tabs = false` the owner starts with the pinned tabs plus one fresh tab when there
  are no pinned tabs. The active tab is restored when it exists, else the first unpinned tab, else the first tab. Nothing about a running process is restored.
3.17.6 **State**: `state.json` gains per tab `pinned` (bool, omitted when false), `pin_cwd` and `color` (§3.16), `version` stays 1, old files load unchanged, unknown fields are ignored.
3.17.7 **Acceptance**: (a) pin two tabs, quit, relaunch: both are back at the top, in order, in their pinned directories with fresh shells, colours and titles intact; (b) `restore_tabs
  = false`: only the pinned tabs (and a fresh tab when none) come back; (c) a second instance started while the first runs opens one fresh tab, does not read or modify `state.json`
  (checked by mtime and content), and its quit leaves the owner's file untouched; (d) quitting the owner and starting a new instance makes the new one the owner (lock released); a crash
  (kill -9) of the owner also releases it; (e) pin / unpin through the menu, the context menu, ⌘⌥P and `flaude-ctl`; (f) a tab cannot be dragged across the divider; (g) numbering
  follows pinned-first order; (h) pure model, ordering and restore-decision logic unit tested; the lock is covered by a real two-process test; driver scripts cover pin, unpin and order;
  (i) `make check` passes, idle CPU unchanged.

---

### 3.18 Sub-agent viewer (milestone M14)
Decided 2026-11-29. A sub-agent has no terminal of its own (it runs inside Claude's process), so clicking its row used to do nothing visible. It now opens the agent's transcript.

3.18.1 **Click**: a click on a sub-agent row (§3.9.1) brings its parent tab to the front and opens the **viewer** on that agent; a click on another sub-agent row switches the viewer to it. The `+N more` row only selects the parent. Double-click does not rename (§3.4.8, nested rows are not renameable).
3.18.2 **Placement**: the viewer is the window's third pane, beside the terminal: sidebar | terminal column | viewer. It opens at 380 pt (the width it last had), narrowest 260 pt; the terminal column never goes below 320 pt. The divider between terminal and viewer is draggable; the sidebar and the viewer keep their widths when the window is resized (the terminal column takes the change); ⌘B (§3.7.6) slides the sidebar with the viewer open. A × in its header closes it. Colours and fonts are the theme tokens (§3.7); the text on screen is redrawn in the new colours on a theme change.
3.18.3 **Data path**: the hooks already carry `transcript_path` (the session transcript) and, on `SubagentStop`, `agent_transcript_path`; `flaude-ctl hook` forwards both as typed `agent.event` fields (absolute paths only, sanitized, at most 1024 characters; never content) and the reducer keeps them (`AgentState.transcript`, `SubAgent.transcript`). The agent's file is the explicit path when known, else `<session>/subagents/agent-<agent_id>.jsonl` (the folder beside the session transcript), else any file there whose name contains the agent id. An `agent_id` containing `/` is never used to build a path.
3.18.4 **Content**: the file is JSONL; each line is parsed tolerantly (a line the parser does not understand is skipped, never fatal, because the format belongs to Claude Code). Shown, in order: the first user message as **TASK** (later ones as PROMPT), the agent's replies, each tool call as `▸ Name  summary` (the most telling argument: path, command, pattern, URL, query, description or prompt, one line, at most 160 characters), each tool result as `↳ one line` (a failed result in the error colour; `(no output)` when empty). Thinking blocks are not shown. A reply or prompt is cut at 4000 characters with an ellipsis. Only the last 4 MiB of a file is read, from a line boundary.
3.18.5 **Live**: while the viewer is open the directory the file is (or will be) in is watched with FSEvents (no polling), debounced 300 ms; the panel re-reads and redraws, and stays at the end when the reader was already there. The directory watch also covers a file that does not exist yet (`Waiting for this agent's transcript to appear…`) and a session that never named a transcript (`Claude Code has not said where this agent's transcript is…`). The heading is `<agent type> · running | waiting for you | finished` and follows the row; when the row is removed (§3.9.3) the viewer stays open on the last content.
3.18.6 **Privacy** (an exception the owner approved, 2026-11-29): this is the one place Flaude reads the CONTENT of an agent's files. It reads only the transcript of the sub-agent the user opened, only while the viewer is open, into memory; closing the viewer discards everything. Nothing read is logged, saved to `state.json`, put on the control socket, or sent anywhere. Everything else keeps §3.8.5's rule: hook events carry typed fields only, and the only new fields are the two paths.
3.18.7 **Not included**: a diff or file viewer (what the agent changed) is parked, owner decision 2026-11-29 (docs/BACKLOG.md). If it returns it must build from the agent's own Edit/Write calls in the transcript, not from git (§1.2).
3.18.8 **Accept**: with a sub-agent running and its transcript on disk, clicking its row opens the panel with the heading, the task and the tool calls; the terminal stays visible and usable beside it; a theme change recolours the text; closing restores the terminal's width; a transcript written while the panel is open appears without any action. Driver: `subagent-start`, `open-subagent`, `expect-viewer`, `expect-viewer-text` (§11.4); scripts `subagent-viewer.ui`, `subagent-viewer-unknown-path.ui`.

### 3.19 Worker jobs (milestone M15)
Decided 2026-11-30 (design discussion with the owner). Purpose: any agent CLI (OpenCode, Cursor, Claude Code, Command Code, …) can be the **orchestrator** and hand tasks to **workers** that are other agent CLIs, with no protocol or tool schema in the orchestrator's context: it only needs a shell. Flaude is a lens on the jobs (a nested row, a notification), not a dependency of them.

3.19.1 **Interface** (`flaude-ctl`, plain shell commands; output is one short line, never a transcript):
  - a. `spawn <harness> <task text | @file> [--cwd <dir>]` creates a job and prints `job <id> <folder>`.
  - b. `wait <id>… [--timeout <s>]` blocks (no polling, no model tokens) until the first listed job is finished or lost and prints `<id> done|failed|lost <exit> <result path>`; at the timeout (default 90 s, below the usual harness limit on a blocking shell command) it prints `<id> running` and exits 0, and the caller calls it again. With several ids it returns for the first one that finishes (`wait-any` behaviour).
  - c. `jobs` lists jobs and states; `kill <id>` ends a running one.
3.19.2 **Harness table** (`config.toml`, `[workers]`): `name = "<shell command template>"`, e.g. `opencode = "opencode run {prompt}"`. `spawn` accepts only a name in the table; the orchestrator can never supply a command. The template is run by `/bin/sh -c`; `{prompt}` is replaced by `"$FLAUDE_TASK"`, an environment variable holding the task text, so the text is never parsed by the shell. A task is at most 64 KiB. A new tool is one line of config. The spawn path never knows a tool's name; only the first-run seeding of §3.19.11 does.
3.19.3 **Job folder**: `~/Library/Application Support/Flaude/jobs/<id>/`, mode 0700, symlinks never followed. The id is a counter; the folder is created with `mkdir`, so concurrent spawns cannot collide (a taken id is retried). Files: `task.md`, `meta.json` (`version`, harness, cwd, parent tab, start time; readers ignore unknown fields), `lock`, `result.md` (the worker's stdout, capped at 1 MiB with a final marker line when cut), `status` (`done <exit>` or `failed <exit>`).
3.19.4 **Algorithm** (the only mechanism; no state decision ever uses a pid, and there is no other fallback. A `pid` file exists only so `wait` can be woken the instant a wrapper dies (kqueue exit event, then the disk decides, re-checking for up to 1 s because the kernel can announce an exit slightly before the lock is released) and so `kill` can signal the wrapper):
  - a. `spawn` writes the folder, then asks the app (the existing `tab.new --run --parent` request) to open a tab running `flaude-ctl run-job <id>`. If the app refuses, the folder is deleted and the error is returned.
  - b. `run-job` takes an exclusive `flock` on `lock` and keeps it for its whole life; it exits without running if the lock is held or `status` exists. It runs the harness template, copies stdout to `result.md` while the terminal shows it live, and as its last act writes `status` through a temporary file and a rename.
  - c. State is computed, never stored: `status` exists → finished (done/failed from its content); no `status`, lock held → running; no `status`, lock not held and never taken → pending, and `lost` once the job is older than `PENDING_GRACE` (30 s); no `status`, lock not held and was taken → lost. The OS drops the lock when the wrapper dies, even on `kill -9`, so a dead wrapper is always detected.
  - d. The lock file descriptor is close-on-exec: a surviving child must never keep a dead job "running". Closing the tab hangs up the terminal; the wrapper also signals the harness's process group.
3.19.5 **Limit**: at most `jobs.max_running` (default 5, `[jobs]` in config) jobs run at once. A `spawn` over the limit fails with `busy <n> running: <ids>`; the orchestrator calls `wait`. There is no queue (a queue would need a state that this algorithm does not have).
3.19.6 **Sidebar**: a worker is an ordinary spawned tab (§3.9) nested under the tab that called `spawn`; no new visual element. Running uses the working ring, `done` the finished mark, `failed` and `lost` the failed badge. A finished worker tab stays until dismissed (owner may change this later). The app learns the final state by watching `status` (FSEvents), not by polling.
3.19.7 **Cleanup**: at launch, finished jobs older than 7 days are deleted; a running or pending job is never deleted.
3.19.8 **Privacy**: the jobs folder holds prompts and answers, so it is private to the user (0700) and never read by Flaude beyond `status`, `meta.json`, and the existence of the lock. Nothing in it goes to the control socket's events or logs.
3.19.9 **Orchestrator instructions**: `docs/ORCHESTRATION.md` (about 100 tokens of text to paste into the orchestrator's instruction file, usually `AGENTS.md`): how to `spawn`, `wait`, and read a result path only when needed.
3.19.10 **Accept**: unit tests for every row of the state table in 3.19.4c; chaos tests that kill the wrapper before the lock, after it, and just before and after the `status` rename, each ending in the right state within a bound; 50 simultaneous spawns give 50 distinct ids; the sixth running job is refused; a disk-full or read-only folder gives a clear error, not a hang; a child holding the lock descriptor cannot occur. Driver script through the real sidebar.
3.19.12 **What a worker tab shows**: `spawn` opens the tab with the title `<harness>: <first line of the task, cut at 44 characters>` and the job's working directory as the tab's directory (so the row's second line is the project path, not the job folder). The wrapper prints a banner first (harness, directory, the task's first line, a note that some tools print only when they finish) and a footer last (`done` or `failed`, exit code, elapsed time), on the terminal only, never in `result.md`. The row's mark is the harness's agent mark (§3.8.2): the agent named by the harness key, else the program its `[workers]` command starts; detection cannot supply it because the `run-job` wrapper is the tab's foreground process. A tab that already has a hook-reported kind keeps it. Accept: `worker-harness-mark.ui`.
3.19.13 **Live feed** (owner decision 2026-12-02: a worker and a sub-agent are the same thing to the user, so both show in the same row anatomy, §3.9.4, and both open the same viewer, §3.18). A harness whose `[workers]` template streams JSON events is understood by `flaude-ctl`: for `prime-agent ... --mode json` (the seeded template) `run-job` reads each stdout line as it arrives, keeps the raw lines in `events.jsonl` (mode 0600, capped at 8 MiB), prints the plain entries on the tab's terminal (`▸ tool  summary`, `↳ result`, replies; the task is not repeated), and writes the worker's last reply to `result.md`, so the orchestrator reads an answer, not events. Any other template keeps §3.19.4b unchanged (stdout copied to `result.md`). Selecting a worker tab whose harness streams opens the viewer beside its terminal on the feed (heading `Worker · running|finished`, TASK, tool calls, results, replies; same FSEvents watch, no polling); selecting any other tab closes a worker feed (a sub-agent's transcript stays until its ×). Privacy: like §3.18.6, the feed is read only while the viewer is open, into memory, and never logged or sent. Unknown lines are skipped. Other tools gain a feed by adding a parser (`jobs/feed.rs`); until then their worker tab shows the banner and the raw stdout. Accept: `feed` unit tests, the wrapper test `a_streaming_harness_gets_a_feed_file_…`, rows of §3.9.4 for sub-agents.
3.19.11 **Automatic setup** (while `general.install_hooks` is on, owner instance only; the same switch and the same launch step as §3.8.5). (a) *Instructions*: when Claude Code's config directory exists, Flaude keeps one block between the markers `<!-- flaude:orchestration:begin -->` and `<!-- flaude:orchestration:end -->` in its user `CLAUDE.md` (`$CLAUDE_CONFIG_DIR` or `~/.claude`), telling the agent to delegate through `flaude-ctl spawn` and never through `nohup` or `&`. Text outside the markers is never changed, an up-to-date block writes nothing, the write is atomic, a symbolic link is followed, a file that is not UTF-8 is refused untouched. (b) *Harness seeding*: once, on the first launch that finds one of `claude`, `codex`, `opencode`, `gemini`, `prime-agent` on `PATH` or in the usual install directories (`/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.cargo/bin`, `~/.bun/bin`, `~/.npm-global/bin`; a Finder or Dock launch does not inherit the shell's `PATH`), a `[workers]` line is added for each one found (the `prime-agent` template uses `--mode json`, §3.19.13) whose key the user has not set (comment-preserving atomic edit, SPEC §3.14.5). A marker file `workers-seeded` in the state directory records it, so a line the user edits or deletes is never put back. A launch that finds none writes nothing and looks again next time. (c) *Safety*: every seeded template is a headless mode checked against the tool's `--help`, may edit files in its working directory (`acceptEdits`, `workspace-write`, `auto_edit`) and never bypasses a permission check; the orchestrator can still only name a harness (§3.19.2). (d) *Notices*: a one-line notice when lines were added or a write failed, nothing otherwise. (e) *Driver*: `expect-delegation installed|missing`; a driven launch does this only when a test sets `FLAUDE_DEBUG_HOOKS_INSTALL` (debug builds read the `PATH` to search from `FLAUDE_DEBUG_WORKER_PATH`). Accept: `scripts/ui-tests/delegation-auto-setup.ui`, plus the negative cases in `hooks-install-off.ui` and `hooks-no-claude.ui`.

## 4. Ghostty Integration Layer

### 4.1 Building libghostty
4.1.1 `scripts/build-ghostty.sh`:
  - a. Clone `supabitapp/ghostty` into `vendor/ghostty` (HTTPS) if missing and check out the pinned SHA (a moved HEAD is re-checked-out); build any other HEAD only with
    `FLAUDE_GHOSTTY_UNPINNED=1`.
  - b. Run: `zig build -Doptimize=ReleaseFast -Demit-xcframework=true -Demit-macos-app=false -Dxcframework-target=native -Dsentry=false --prefix vendor/.build/ghostty`
  - c. Copy `macos/GhosttyKit.xcframework` to `vendor/.build/ghostty/GhosttyKit.xcframework`.
  - d. Outputs: the static library + `ghostty.h` (in the xcframework), and `share/ghostty` + `share/terminfo` (resources).
  - e. Cache: write a fingerprint (SHA + zig version + script hash). Skip the build when it matches.
4.1.2 Requires Zig 0.16.0 (`brew install zig@0.16`; plain `zig` is 0.17 and won't work). The script prefers the `zig@0.16` keg, checks `zig version`, and fails with a clear message.
4.1.2a Requires Xcode's **Metal Toolchain** to compile the shaders (`xcodebuild -downloadComponent MetalToolchain`, ~840 MB). Without it the build fails at `metal Ghostty (Ghostty.ir)`.
4.1.2b Output (verified at M0): `GhosttyKit.xcframework/macos-arm64/libghostty-internal.a` + `Headers/ghostty.h`; resources in `share/ghostty` and `share/terminfo`.
4.1.3 Build time is several minutes cold; the fingerprinted cache (`make ghostty`) skips it. There is no CI (§11.2.4).

### 4.2 `ghostty-sys` crate
4.2.1 `build.rs`:
  - a. Locate the xcframework (env `GHOSTTY_XCFRAMEWORK` overrides the default path).
  - b. Run `bindgen` on `ghostty.h`: allowlist `ghostty_.*`, `GHOSTTY_.*`; C enums become plain consts that cross FFI as ints, deriving `Debug` and `Default`.
  - c. `cargo:rustc-link-search` → the xcframework slice dir; `cargo:rustc-link-lib=static=ghostty`.
  - d. Link system frameworks: AppKit, Foundation, CoreFoundation, CoreGraphics, CoreText, CoreVideo, Metal, MetalKit, QuartzCore, IOSurface, Carbon, UniformTypeIdentifiers, plus `c++`.
    The list was fixed at M0 from linker errors and mirrors Ghostty's macOS Xcode project.
  - e. `rerun-if-changed` on the header and the library.
4.2.2 Exposes only the raw `unsafe` bindings. No logic.

### 4.3 `ghostty` safe wrapper (module inside the app crate: `src/ghostty/`)
4.3.1 `Ghostty::init()`:
  - a. Set `GHOSTTY_RESOURCES_DIR` to the bundled `share/ghostty` (dev: `vendor/.build/ghostty/share/ghostty`).
  - b. Make `share/terminfo` discoverable (bundle it next to the resources dir, as Ghostty.app does) so `TERM=xterm-ghostty` works in child shells.
  - c. Call `ghostty_init(argc, argv)` once and check for 0.
4.3.2 `Config`:
  - a. `ghostty_config_new` → Flaude `defaults.conf` (§3.7.1d) → `load_default_files` (user's `~/.config/ghostty/config`) → `load_recursive_files` → `[ghostty] extra_config` if set →
    the final override layer (d) → `finalize`.
  - b. Collect diagnostics (`ghostty_config_diagnostics_count` / `get_diagnostic`), log them, show a non-blocking banner if any exist.
  - c. Live reload: watch both files and on change build a new config, then `ghostty_app_update_config` and update each surface. Watched paths are canonicalised before comparing, so a
    config under a symlinked directory (for example `~/.config` pointing into a dotfiles repo) still reloads.
  - d. **Static `title` must not freeze tab titles.** A `title = "..."` line in the user's Ghostty config makes libghostty ignore every terminal title change (verified in `Surface.zig`:
    "ignoring title change request since static title is set via config"), which would silence §3.10.3 and §3.13 titles. Flaude loads a final override layer after the user's files that
    resets `title` to its default (unset); the user's own value is never edited on disk. The same layer carries the resolved `theme = light:<L>,dark:<D>` (§3.14.4).
4.3.3 `App` (one per process):
  - a. Build `ghostty_runtime_config_s` with `userdata` = NULL; callbacks reach a process-wide controller instead of a state pointer.
  - b. `supports_selection_clipboard = false`.
  - c. Callbacks: §4.4.
  - d. `ghostty_app_new(&runtime, config)`.
  - e. `ghostty_app_set_focus` on `NSApplication` did-become-active / did-resign-active.
  - f. `ghostty_app_keyboard_changed` on input-source change notifications.
4.3.4 `Surface` (one per tab):
  - a. `ghostty_surface_config_new()`, then set: `platform_tag = MACOS`, `platform.macos.nsview = TerminalView*`, `userdata = TabId` (boxed), `scale_factor = window.backingScaleFactor`,
    `working_directory`, `env_vars` (§7.2), `context = WINDOW` (first tab) / `TAB` (later tabs), `initial_input` for a spawned tab's `--run` command (§3.9.5). `command` = NULL (Ghostty
    runs the user's login shell).
  - b. `ghostty_surface_new(app, &cfg)`; NULL → error. No tab exists yet, so the error is shown in the notice pill (one line, §4.3.2b) and the app keeps running; never panic across the FFI boundary.
  - c. Drop → `ghostty_surface_free`. Drop order: surface before view.
4.3.5 Threading rules:
  - a. All `ghostty_app_*` / `ghostty_surface_*` calls happen on the main thread.
  - b. The wakeup callback can fire on any thread. It only posts work to the main queue.
  - c. Callback trampolines are `extern "C"`, catch panics (`std::panic::catch_unwind`), and never unwind into Zig.

### 4.4 Runtime callbacks
| Callback | Behaviour |
|---|---|
| `wakeup_cb(userdata)` | Coalesce: if no tick is pending, `dispatch_async(main, ghostty_app_tick)`. |
| `action_cb(app, target, action)` | Dispatch on `action.tag` (§4.5). Return `true` if handled. |
| `read_clipboard_cb(ud, kind, state)` | Read `NSPasteboard.general` string → `ghostty_surface_complete_clipboard_request(surface, str, state, confirmed=false)`. |
| `confirm_read_clipboard_cb(...)` | Show an `NSAlert` ("Allow program to read clipboard?") and complete or deny. |
| `write_clipboard_cb(ud, kind, contents, n, confirm)` | Write the `text/plain` entry to `NSPasteboard.general`. If `confirm`, ask first (OSC 52 writes): a write has no completion callback, so the alert is modal here and the return value reports what actually happened — `true` only when the user allowed it and the pasteboard took the text. |
| `close_surface_cb(ud, process_alive)` | Close the tab. If `process_alive` and confirm-close is enabled, confirm first. |

### 4.5 Actions handled
4.5.1 Handled in v1 (parsed in `ghostty/callbacks.rs`):
| Action | Handling |
|---|---|
| `SET_TITLE` / `SET_TAB_TITLE` | Update the tab's auto-title (ignored if the user renamed the tab). |
| `PWD` | Update the tab's cwd (sidebar line 2, persisted). |
| `SHELL_READY` | Trigger an agent check (§3.10.2). |
| `NEW_TAB` | Create a tab inheriting the cwd (`ghostty_surface_inherited_config(..., TAB)`). |
| `CLOSE_TAB` | Close the target tab. |
| `GOTO_TAB` | Previous / next / last / index → select. |
| `MOVE_TAB` | Reorder by offset. |
| `RENDER` | `setNeedsDisplay` on the target view. |
| `MOUSE_SHAPE` | Map to `NSCursor` (text, pointer, default, …). |
| `MOUSE_VISIBILITY` | `NSCursor.setHiddenUntilMouseMoves`. |
| `MOUSE_OVER_LINK` | Show a link-preview label in the bottom-left of the terminal area. |
| `OPEN_URL` | `NSWorkspace.open`. |
| `RING_BELL` | If tab not active → bell status (§7.4). No sound. |
| `DESKTOP_NOTIFICATION` | Post a `UNUserNotification` (title + body); mark the tab needs-input. |
| `SHOW_CHILD_EXITED` | Exit banner (§3.5.3). |
| `PROGRESS_REPORT` | (OSC 9;4) Show a progress state in the row; counts as "working". |
| `COMMAND_FINISHED` | Clears progress; if the tab isn't active, mark it done. |
| `SECURE_INPUT` | Enable/disable `EnableSecureEventInput`. |
| `CONFIG_CHANGE` / `RELOAD_CONFIG` | Reload config (§4.3.2c). |
| `OPEN_CONFIG` | Open the Ghostty config file. |
| `START_SEARCH` / `END_SEARCH` / `SEARCH_TOTAL` / `SEARCH_SELECTED` | Drive the find bar (§6.5 `find*`). |
| `QUIT` | `NSApp.terminate`. |
| `CELL_SIZE` | Store it (used for resize increments, optional). |
| `RENDERER_HEALTH` | Log, and show the one-line notice pill while unhealthy (the same pill as config problems). |
4.5.2 Explicitly ignored (return `false`): `NEW_SPLIT`, `GOTO_SPLIT`, `RESIZE_SPLIT`, `EQUALIZE_SPLITS`, `TOGGLE_SPLIT_ZOOM`, `NEW_WINDOW`, quick terminal, inspector, tab overview,
  command palette, float window, check for updates.
4.5.3 Unknown tags: log at `debug` and return `false`.

---

## 5. Terminal View (NSView subclass)

### 5.1 Class
5.1.1 `TerminalView` via `objc2::define_class!`, subclass of `NSView`, ivars: `surface: Cell<Option<SurfaceHandle>>`, `tab_id`, `marked_text: RefCell<NSMutableAttributedString>`,
  `key_text_accumulator: RefCell<Option<Vec<String>>>`, `tracking_area`.
5.1.2 `wantsLayer` is NOT set: libghostty attaches its Metal layer itself (setting it first breaks that). Do not draw in `drawRect:`.
5.1.3 `acceptsFirstResponder = true`; `isOpaque` is left at the AppKit default (background opacity is Ghostty's).
5.1.4 Conforms to `NSTextInputClient` (IME, §6.2).

### 5.2 Geometry
5.2.1 `viewDidChangeBackingProperties` → `ghostty_surface_set_content_scale(sx, sy)`, then resize.
5.2.2 `setFrameSize:` → `ghostty_surface_set_size(px_w, px_h)` using `convertSizeToBacking`.
5.2.3 `viewDidMoveToWindow` → set the display id (`ghostty_surface_set_display_id`, CGDirectDisplayID from the screen's `NSScreenNumber`) and refresh the scale.
5.2.4 Window screen change → update the display id.

### 5.3 Visibility and focus
5.3.1 Activating tab X: hide the old view (`isHidden = true`, `ghostty_surface_set_occlusion(false)`, `set_focus(false)`); show X (`isHidden = false`, `set_occlusion(true)`,
  `set_focus(true)`), then `window.makeFirstResponder(X)`.
5.3.2 `becomeFirstResponder` / `resignFirstResponder` → `ghostty_surface_set_focus`.
5.3.3 Window key / resign-key → focus on the active surface only.

---

## 6. Input

### 6.1 Keyboard
6.1.1 Precedence (highest first):
  - a. **Flaude app shortcuts** (§6.5) via the main menu's key equivalents.
  - b. **Ghostty keybinds** (`ghostty_surface_key_is_binding` in `performKeyEquivalent:`). Ghostty binds that duplicate an app shortcut (e.g. ⌘T) are routed through Ghostty's action
    callback (`NEW_TAB`), so either path gives the same result.
  - c. Everything else goes to the terminal.
6.1.2 `keyDown:`:
  - a. Start a text accumulator, call `interpretKeyEvents:` (drives IME and dead keys, §6.2).
  - b. Build `ghostty_input_key_s`: `action` = PRESS or REPEAT (`event.isARepeat`), `keycode = event.keyCode` (native macOS virtual keycode), `mods` from `modifierFlags` (incl.
    right-side bits), `consumed_mods` from `ghostty_surface_key_translation_mods`, `text` = accumulated text (UTF-8, NUL-terminated, omitted for control characters / function-key
    private-use range), `unshifted_codepoint` from `charactersByApplyingModifiers: 0`, `composing` = has marked text.
  - c. `ghostty_surface_key(surface, ev)`.
6.1.3 `keyUp:` → RELEASE event (no text).
6.1.4 `flagsChanged:` → press/release of the modifier key (so Ghostty sees bare modifier events).
6.1.5 Option-as-Alt follows Ghostty's `macos-option-as-alt` config (handled by Ghostty when mods/text are passed correctly).

### 6.2 IME / composed input (`NSTextInputClient`)
6.2.1 `insertText:replacementRange:` → if inside keyDown append to the accumulator; otherwise `ghostty_surface_text`. Clear marked text.
6.2.2 `setMarkedText:selectedRange:replacementRange:` → store it, `ghostty_surface_preedit(text)`.
6.2.3 `unmarkText` → clear, `ghostty_surface_preedit(NULL, 0)`.
6.2.4 `firstRectForCharacterRange:` → `ghostty_surface_ime_point` → convert to screen coordinates (positions the candidate window at the cursor).
6.2.5 `doCommandBySelector:` → no-op (Ghostty handles the raw key).
6.2.6 Acceptance: Japanese/Chinese input, `´ + e = é` dead keys, and emoji picker (⌃⌘Space) all work.

### 6.3 Mouse
6.3.1 Tracking area (`.mouseMoved`, `.mouseEnteredAndExited`, `.activeAlways`, `.inVisibleRect`).
6.3.2 `mouseMoved:` / `*Dragged:` → `ghostty_surface_mouse_pos(x, y_flipped, mods)` in points.
6.3.3 `mouseDown:` / `mouseUp:` (left, right, other) → `ghostty_surface_mouse_button`. Right-click: if `ghostty_surface_mouse_captured` is false → show a context menu (Copy, Paste,
  Select All, Clear); else forward to the program.
6.3.4 `scrollWheel:` → `ghostty_surface_mouse_scroll(dx, dy, scroll_mods)`; scroll mods encode precision (trackpad) and momentum phase.
6.3.5 `pressureChangeWithEvent:` → `ghostty_surface_mouse_pressure` (QuickLook on force-click is optional).
6.3.6 Clicking an inactive window focuses it without sending a click to the terminal (`acceptsFirstMouse` = false by default).

### 6.4 Clipboard and editing
6.4.1 ⌘C → `ghostty_surface_binding_action("copy_to_clipboard")`; ⌘V → `"paste_from_clipboard"`; ⌘A → `"select_all"`. Wired as menu items so the responder chain works.
6.4.2 Pasting multiline text uses Ghostty's bracketed paste. Unsafe-paste confirmation follows Ghostty config (`clipboard-paste-protection`).
6.4.3 Dragging files onto the terminal inserts shell-escaped paths (`ghostty_surface_text`).

### 6.5 App shortcuts (defaults; remappable in §8.2 `[keybinds]`)
Default ids and chords are `Keybinds::DEFAULTS` in `crates/flaude/src/keybinds.rs`; the menu takes each
item's chord from that table, so an override rebuilds the menu. Verified by driver scripts (`cmd+…` chords).
| Id | Default | Menu item |
|---|---|---|
| `new_tab` | ⌘T | Shell ▸ New Tab (cwd = active tab's cwd, else `$HOME`) |
| `new_tab_in_directory` | ⌘⇧T | Shell ▸ New Tab in Directory… (`NSOpenPanel`, directories only) |
| `close_tab` | ⌘W | Shell ▸ Close Tab (confirm if a process other than the shell is running) |
| `close_window` | ⌘⇧W | Shell ▸ Close Window (confirm if any tab is busy) |
| `rename_tab` | ⌘⇧R | Shell ▸ Rename Tab |
| `pin_tab` | ⌘⌥P | Shell ▸ Pin Tab / Unpin Tab (§3.17.3) |
| `toggle_sidebar` | ⌘B | View ▸ Toggle Sidebar |
| `increase_font` / `decrease_font` / `reset_font` | ⌘+ / ⌘- / ⌘0 | View ▸ Increase / Decrease / Reset Font Size |
| `activity` | ⌘⌥M | View ▸ Activity (§3.15) |
| `next_tab` / `next_tab_alt` | ⌃Tab / ⌘⇧] | Window ▸ Next Tab / Show Next Tab |
| `previous_tab` / `previous_tab_alt` | ⌃⇧Tab / ⌘⇧[ | Window ▸ Previous Tab / Show Previous Tab |
| `jump_needs_input` | ⌘J | Window ▸ Jump to Next Needing Input |
| `move_tab_up` / `move_tab_down` | ⌘⌥↑ / ⌘⌥↓ | Window ▸ Move Tab Up / Down |
| `clear_screen` | ⌘K | Edit ▸ Clear Screen (`binding_action "clear_screen"`) |
| `find` / `find_next` / `find_previous` | ⌘F / ⌘G / ⌘⇧G | Edit ▸ Find… / Find Next / Find Previous (Ghostty search actions) |
| `open_config` | ⌘, | Flaude ▸ Settings… (§3.14) |
Fixed (not remappable): ⌘1…⌘8 go to tab N, ⌘9 last tab (Window menu); ⌘Q Quit (confirm if any tab is busy;
`ghostty_app_needs_confirm_quit`); ⌘C / ⌘V / ⌘A system items.
Menu validation: an item that can no longer do anything is disabled — delegate items from one pure
decision over a controller snapshot of the tab state (`menu_enabled`, `context_enabled` for the
§3.4.7 context menu), the terminal's Copy through its own `validateMenuItem:`.

---

## 7. Tabs and Agent Status

### 7.1 Tab model
```rust
struct Tab {
    id: TabId,                 // UUID v4, stable for the tab's lifetime and across restores
    custom_title: Option<String>,
    auto_title: String,        // from SET_TITLE; default = shell / cwd basename
    cwd: PathBuf,              // from PWD; initial = requested dir
    status: TabStatus,         // §7.4
    unread: bool,              // status changed while inactive
    exited: Option<u32>,       // Some(code) once the shell exited (exit banner)
    parent: Option<TabId>,     // spawned tab: the creating tab (§3.9.5)
    agent: AgentInfo,          // kind, session title, activity (§3.8.4)
    pinned: bool,              // §3.17.1
    pin_cwd: Option<PathBuf>,  // §3.17.1
    color: TabColor,           // palette slot (§3.16)
}
struct TabStore { tabs: Vec<Tab>, active: Option<TabId>, mru: Vec<TabId> }
```
7.1.1 Display title = `custom_title` ?? `auto_title`, resolved by §3.8.1 (agent session title sits between them).
7.1.2 `TabStore` is the single source of truth, main-thread only. The sidebar is a view of it and updates through a `TabStoreChanged` notification (simple observer list).
7.1.3 **State management rules**
  - a. One mutation entry point per intent on the controller (`activate`, `create`, `close`, `rename`, `move`, `set_status`, `set_title`, `set_cwd`). Each mutates the store, then emits
    **one typed change event** (`Inserted(i)`, `Removed(i)`, `Moved(from,to)`, `Updated(id, fields)`, `Activated(old,new)`).
  - b. Views never own state. NSTableView selection is not used (`selectionHighlightStyle = none`); rows draw selected/hover from the store plus local hover only.
  - c. Updates are granular: `Updated` refreshes only that row's views (no `reloadData`); insert/remove/move use the table's animated row APIs.
  - d. `activate(id)` is the only code path that changes visibility, occlusion, focus, first responder, window title, and the selected row, always in that order and idempotently.
  - e. High-frequency inputs are coalesced: `SET_TITLE` / `PWD` / status per tab are applied at most once per display frame (or 100 ms); identical values are dropped before emitting
    events.

### 7.2 Tab lifecycle
7.2.1 **Create**: allocate a `TabId` → create the `TerminalView` → `ghostty_surface_new` with env:
  - `FLAUDE=1`
  - `FLAUDE_TAB_ID=<uuid>`
  - `FLAUDE_SOCKET=<socket path>` (§7.5)
  - `FLAUDE_CTL=<path to flaude-ctl>`
  - `PATH` prepend: the app bundle's `Contents/MacOS` (so `flaude-ctl` is callable)
  - Ghostty sets `TERM`, `TERM_PROGRAM=ghostty`, `COLORTERM` itself; do not override.
7.2.2 **Activate** (a tab, or the app coming back to the front): §5.3.1; clear `unread`; if status is
  `Done`, reset it to `Idle`. Update the MRU list.
7.2.3 **Close**: if `ghostty_surface_needs_confirm_quit` and `confirm_close_busy` (§8.2) → confirm dialog → `ghostty_surface_request_close` (Ghostty then calls `close_surface_cb`) →
  remove the view, free the surface, select the MRU neighbour (else the next, else the previous). Closing the last tab follows `close_last_tab`: `new_tab` (default) or `close_window`.
7.2.4 **Process exit**: §3.5.3 (`on_exit`: banner / close / restart).
7.2.5 **Rename**: sets `custom_title`; empty string clears it.
7.2.6 **Reorder**: drag or shortcut; persisted.

### 7.3 Status signals, no hooks required (M2/M3)
7.3.1 Bell (BEL) in an inactive tab → `Bell`.
7.3.2 OSC 9 / OSC 777 desktop notification → `NeedsInput` + macOS notification (when the app isn't frontmost or the tab is inactive).
7.3.3 OSC 9;4 progress → `Working`; progress cleared → `Done` if inactive.
7.3.4 Note: Claude Code can emit terminal notifications (its notification channel setting). This gives basic attention dots with zero setup.

### 7.4 `TabStatus`
| State | Glyph | Set by | Cleared by |
|---|---|---|---|
| `Idle` | none | default | — |
| `Working` | rotating arc | hook `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `agent-turn-complete`; progress report | `Stop`, `SessionEnd`, `NeedsInput`; `Interrupt` / `PostToolUseFailure` with `is_interrupt` → Idle (§3.12.4) |
| `NeedsInput` | orange dot | hook `Notification` (except `notification_type: idle_prompt`, which fires on every idle turn and is ignored), `PermissionRequest`; desktop notification | next `UserPromptSubmit` / `PreToolUse`, or activating the tab (dot only; state stays until the agent continues) |
| `Done` | green dot | hook `Stop` while the user is not viewing the tab (the tab inactive or the app in the background, §7.7.2); command finished | activating the tab; the app becoming active again (the active tab's `Done` is acknowledged, §7.2.2) |
| `Bell` | small dot | BEL while inactive | activating the tab |
7.4.1 `SubagentStop` doesn't change the root state. A `Stop` whose `background_tasks` lists running sub-agents keeps the tab `Working` (§3.12) instead of `Done`; other task types do
  not. A `SessionStart` starts a new session (Idle, no sub-agents) unless it continues the current one: `source: compact`, or `resume` while the tab is `Working`, keeps the phase and
  the sub-agents.
7.4.2 Debounce `Working` → `Done` by 1.5 s to avoid flicker during quiet tool gaps.
7.4.3 Ignore events whose `FLAUDE_TAB_ID` doesn't match a live tab.

### 7.5 Control socket (M5)
7.5.1 Unix domain socket at `~/Library/Application Support/Flaude/run/flaude-<pid>.sock`, mode 0600, in an owner-only directory (0700). Unix socket paths are limited to ~104 bytes on
  macOS: if the run dir (including a `FLAUDE_RUN_DIR` override) makes the path longer than 100 bytes, the socket moves to `/tmp/flaude-<uid>/flaude-<pid>.sock` instead. The fallback
  directory is created 0700 and verified by lstat (real directory, owned by the current uid, mode 0700); a pre-existing symlink or foreign-owned directory is refused and a notice pill
  says agent status is disabled. `flaude-ctl` discovers sockets in both locations; stale sockets of dead pids are removed at launch, the live one on clean quit.
7.5.2 Protocol: one JSON object per line, request → response.
```json
{"v":1,"id":"<req-uuid>","method":"agent.event","params":{"tab_id":"<uuid>","agent":"claude","event":"Stop","session_id":"...","payload":null}}
{"v":1,"id":"<req-uuid>","ok":true}
```
7.5.3 Methods in v1 (`crates/flaude-proto/src/protocol.rs`): `agent.event`, `session.info` (§3.11.4), `tab.list`, `tab.new {cwd?, title?, parent_tab_id?, run?}` (§3.9.5), `tab.focus
  {tab_id}`, `tab.rename {tab_id,title}`, `tab.pin {tab_id}`, `tab.unpin {tab_id}` (§3.17.3), `ping`.
7.5.4 Server: a dedicated thread accepts connections and parses requests, then posts typed commands to the main queue; responses are sent back over a oneshot channel. Max message 1 MiB.
  Per-connection timeout 2 s.

### 7.6 `flaude-ctl` CLI (M5)
7.6.1 Shipped in `Contents/MacOS/flaude-ctl`.
7.6.2 `flaude-ctl hook <agent> <event>`: reads the hook JSON from stdin and sends `agent.event` using `FLAUDE_SOCKET` + `FLAUDE_TAB_ID`. **If those env vars are absent it exits 0
  silently**, so hooks are harmless outside Flaude. Never blocks the agent: 300 ms total budget (raisable up to 60 s with `FLAUDE_HOOK_BUDGET_MS` for debugging), always exits 0.
7.6.3 `flaude-ctl tab new [--cwd D] [--title T] [--run CMD] [--parent ID | --no-parent]`, `tab list|focus|rename|pin|unpin …` for scripting (§3.9.5, §3.17.3); `flaude-ctl ping`.
7.6.4 `flaude-ctl install-hooks claude [--dry-run]`: merges hook entries into Claude Code's config (`~/.claude/settings.json` →
  `hooks.{UserPromptSubmit,PreToolUse,PostToolUse,PostToolUseFailure,Notification,PermissionRequest,Stop,SubagentStart,SubagentStop,SessionStart,SessionEnd}` each running `flaude-ctl
  hook claude <Event>`). Shows a diff, writes a timestamped backup first, and is idempotent. The app runs the same installer by itself at launch (§3.8.5): owner instance only, only when Claude Code's config directory exists and a hook is missing, never on a file it cannot parse. The status-line bridge (§3.11.3) is never installed automatically: it wraps one of the user's own commands.
  There is no Codex installer (§1.2.7, removed 2026-11-26). `flaude-ctl hook codex <Event>` is still accepted and exits 0 at once, so a `~/.codex/hooks.json` entry installed by an
  earlier version keeps working; the file itself is never touched.
7.6.5 `flaude-ctl uninstall-hooks claude` removes only our entries. `install-statusline` / `uninstall-statusline` follow the same rules (§3.11.3).

### 7.7 Notifications
7.7.1 `UNUserNotificationCenter` (needs the app bundle; unbundled dev runs log instead). Permission is requested the first time a notification is needed.
7.7.2 Posted when a tab goes `NeedsInput` or `Done` while the app isn't frontmost or the tab is inactive.
7.7.3 Clicking a notification activates the app and selects the tab (`userInfo.tab_id`); one notification per tab, replaced, cleared on activation.
7.7.4 Dock badge = number of tabs with `NeedsInput`.
7.7.5 `notifications.sound = true` adds the system sound to a posted notification (default off). ⌘J (`jump_needs_input`) jumps to the next tab needing input after the active one,
  wrapping (the code comment cites this number for that rule).

---

## 8. Persistence and Config

### 8.1 State (`~/Library/Application Support/Flaude/state.json`)
```json
{
  "version": 1,
  "window": {"frame": [x, y, w, h], "sidebar_width": 232, "sidebar_collapsed": false},
  "tabs": [{"id": "uuid", "custom_title": null, "cwd": "/Users/me/code/api", "parent_id": null,
            "pinned": true, "pin_cwd": "/Users/me/code/api", "color": 3}],
  "active_tab": "uuid"
}
```
Optional fields (`custom_title`, `parent_id`, `pin_cwd`, `color`, `window.frame`) are omitted when empty;
`pinned` is omitted when false; `active_tab` may be null. Only the owner instance reads and writes the file (§3.17.4).
8.1.1 Saved with a 500 ms debounce on change and on quit. Atomic write (temp file + rename).
8.1.2 On launch (owner): restore per §3.17.5 with fresh shells in the saved cwd (falls back to `$HOME` if the cwd is missing). `restore_tabs = true` by default.
8.1.3 Corrupt or unknown version → back it up to `state.json.bak-<ts>` and start fresh.

### 8.2 Flaude config (`~/.config/flaude/config.toml`)
Every key is optional; unknown keys are tolerated and preserved. Defaults from `crates/flaude/src/config.rs`:
```toml
[general]
restore_tabs = true         # restore unpinned tabs on launch (§3.17.5)
on_exit = "banner"          # banner | close | restart (§3.5.3)
close_last_tab = "new_tab"  # new_tab | close_window (§7.2.3)
confirm_close_busy = true   # confirm before closing a tab with a running process
default_cwd = "~"           # first tab when nothing is restored

[sidebar]
width = 232                 # persisted; 168–320
show_cwd = true
compact = false
vibrancy = false
agent_activity = true       # activity label in the subtitle (§3.8.3)
show_subagents = true       # child rows (§3.9.4)
detect_agents = true        # zero-setup detection (§3.10.5)
title_status = false        # experimental title hint (§3.13.1)
tab_colors = true           # tab colour accents (§3.16.4)

[appearance]
mode = "system"             # system | light | dark (§3.14.4)
# light_theme = "<name>"    # unset by default
# dark_theme = "<name>"     # unset by default

[notifications]
enabled = true
sound = false

[workers]
# opencode = "opencode run {prompt}"  # harness template for `flaude-ctl spawn` (§3.19.2); one key per harness name

[jobs]
# max_running = 5                      # at most this many jobs run at once (§3.19.5)

[keybinds]
# one key per action id of §6.5, e.g. new_tab = "cmd+t"; a value that does not parse keeps the default

[ghostty]
# extra_config = "~/.config/flaude/ghostty.conf"   # a Flaude-specific Ghostty config, layered after the user's
```
There is no `[agents]` section. `[workers]` and `[jobs]` (§3.19) are read by `flaude-ctl`; the app tolerates and preserves them like any unknown table. `general.install_hooks` (default true) lets the app keep Claude Code's hooks installed (§3.8.5) and set up worker delegation (§3.19.11); the status line is installed only by the explicit `flaude-ctl install-statusline` (§3.11.3).
8.2.1 Terminal settings (font, theme, cursor, scrollback, option-as-alt, …) come from **Ghostty's own config**. Flaude doesn't duplicate them.
8.2.2 Invalid config → a logged error and a banner naming the line and key (the Settings window shows a message and disables its controls, §3.14.5). A syntax error uses the defaults for everything; a value of the wrong type costs only its own setting (that line is skipped, every other key applies).

---

## 9. Application Shell

### 9.1 Startup sequence
9.1.1 Init logging: `tracing` to stderr only. oslog and a rotated `~/Library/Logs/Flaude/flaude.log` are **not required** (decided 2026-11-26: a single-user local app keeps stderr, which `launchctl`/Terminal already capture; nothing is lost).
9.1.2 `NSApplication.sharedApplication`, activation policy `.regular`, install the main menu (§9.2).
9.1.3 `Ghostty::init` → `Config` → `App`.
9.1.4 Take the instance lock (owner or guest, §3.17.4) → load state → create the window → restore tabs (or open one tab in `default_cwd`).
9.1.5 Start the control socket (M5).
9.1.6 `NSApp.run()`.

### 9.2 Main menu
9.2.1 Flaude: About Flaude, Settings… (⌘,), Set Up Agent Status…, Hide, Quit.
9.2.2 Shell: New Tab, New Tab in Directory…, Close Tab, Close Window, Rename Tab, Pin Tab / Unpin Tab.
9.2.3 Edit: Copy, Paste, Select All, Clear Screen, Find…, Find Next, Find Previous.
9.2.4 View: Toggle Sidebar, Increase / Decrease / Reset Font Size, Activity.
9.2.5 Window: Minimize, Zoom, Next Tab, Show Next Tab, Previous Tab, Show Previous Tab, Jump to Next Needing Input, Move Tab Up/Down, Tab 1–8, Last Tab.

### 9.3 Quit
9.3.1 If any tab is busy (`ghostty_app_needs_confirm_quit`) → confirm.
9.3.2 Save state → free surfaces → `ghostty_app_free` → remove the socket (owner only saves, §3.17.4).

### 9.4 Packaging
9.4.1 `scripts/bundle.sh` (`make app`) assembles `target/Flaude.app`:
   - `Contents/MacOS/flaude`, `Contents/MacOS/flaude-ctl`
   - `Contents/Resources/ghostty/…`, `Contents/Resources/terminfo/…`, `AppIcon.icns` (`scripts/make-icon.py`)
   - `Contents/Info.plist` from `resources/Info.plist.tmpl`: `CFBundleIdentifier = dev.flaude.app`, `LSMinimumSystemVersion = 13.0`, `NSHighResolutionCapable = true`,
     `NSSupportsAutomaticGraphicsSwitching = true`.
9.4.2 Ad-hoc codesign (`codesign -s - --deep`) for local use. Notarization is out of scope for v1.
9.4.3 `make run` builds + bundles + opens the app. `cargo run` also works unbundled for dev (resources resolved from `vendor/.build`; notifications are skipped unbundled, §7.7.1).

---
## 10. Repository Layout
```
flaude/
├── SPEC.md                   # this document
├── CLAUDE.md                 # working rules for agents: commands, UI driver command list
├── README.md                 # install and first steps; the full manual is docs/REFERENCE.md
├── Cargo.toml                # workspace
├── clippy.toml               # complexity limits (§11.2.0b)
├── Makefile                  # ghostty, info, build, check, ui-test, complexity, app, run
├── crates/
│   ├── ghostty-sys/          # build.rs + bindgen + link (§4.2)
│   ├── flaude-proto/         # socket request/response types, paths, status reducer (shared by app + ctl)
│   ├── flaude-ctl/           # CLI (§7.6, §3.11): main, hook, install, statusline, diff, base64
│   └── flaude/               # the app
│       └── src/
│           ├── main.rs, boot.rs, delegate.rs   # NSApplication delegate, startup/quit (§9)
│           ├── menu.rs, keybinds.rs            # main menu + shortcuts (§6.5, §9.2)
│           ├── controller/   # one module per intent (actions, activate, commands, lifecycle, spawn, session,
│           │                 # signals, detect, cwd, coalesce, ipc_handler, reload, settings, theme_sync, search, …)
│           ├── window/      # NSWindow, split view, header title, traffic lights, find bar, pill (§3.2, §3.2.5)
│           ├── sidebar/     # row and child-row views, pure layout, guide, drag/drop, context menu (§3.3–3.4, §3.9.4)
│           ├── terminal_view/ # NSView subclass: geometry, focus, keys, IME, pointer (§5–6)
│           ├── settings_window/, activity/  # Settings window (§3.14), Activity panel and sampler (§3.15)
│           ├── agent_detect/  # foreground-process detection and classification (§3.10)
│           ├── ghostty/       # safe wrapper: init, config, app, surface, callbacks (§4)
│           ├── debug_input/, debug_hooks.rs  # in-process input driver (§11.4)
│           ├── tabs.rs        # Tab, TabStore, lifecycle (§7.1–7.2); status.rs  # TabStatus (§7.3–7.4)
│           ├── theme.rs, themes.rs  # design tokens, geometry constants, theme resolution (§3.7, §3.14.3)
│           ├── instance.rs (§3.17.4), ipc.rs (§7.5), notify.rs (§7.7), persist.rs (§8.1)
│           ├── config.rs, config_edit.rs  # config.toml reading and comment-preserving writes (§8.2, §3.14.5)
│           ├── widgets.rs, watch.rs, clipboard.rs, title_log.rs, bin/hold-lock.rs (lock test helper)
├── scripts/   # build-ghostty.sh, bundle.sh, make-icon.py; ui-test.sh + ui-tests/*.ui (§11.4);
│              # complexity.py, leak-check.sh, leak-gate.py
├── docs/      # REFERENCE.md, BACKLOG.md, ORCHESTRATION.md, perf.md, manual-tests/ (milestones.md, RELEASE.md, ACTIVE-WINDOW.md)
├── resources/ # Info.plist template, icon
├── third_party/NOTICES
└── vendor/                   # git-ignored: ghostty checkout + build output
```

---

## 11. Quality

### 11.1 Safety rules
11.1.1 Ghostty FFI `unsafe` lives in `ghostty-sys` + `src/ghostty/`; process inspection in `agent_detect/` and `activity/`; objc2 calls in the UI modules. Each `unsafe` block gets a `//
  SAFETY:` comment.
11.1.2 Callback userdata pointers point to `'static` / pinned Rust state (the runtime `userdata` is NULL, §4.3.3a). Surface userdata is a boxed `TabId` that is looked up in `TabStore`,
  never a raw `&Tab`.
11.1.3 No panics across FFI (§4.3.5c).
11.1.4 C strings passed to Ghostty stay alive for the duration of the call (`CString` held in scope). `ghostty_string_s` / `ghostty_text_s` are always freed with their matching free
  function.

### 11.2 Code quality standards (enforced)
11.2.0a **Readable over clever.** One statement per line; no condensed one-liners (no long combinator chains that hide control flow, no nested closures in expressions, no `match` packed
  into one line). Prefer early returns and `let … else` over deep nesting. Descriptive names; no abbreviations except well-known ones (`cwd`, `id`, `pid`).
11.2.0b **Complexity limits** (`clippy.toml`, `[workspace.lints.clippy]`; `make check` runs with `-D warnings`): cognitive complexity ≤ 12, function ≤ 60 lines, nesting ≤ 4, ≤ 6
  parameters. Split by responsibility, not mechanically (e.g. `keyDown` → `build_key_event`, `send_key`, `handle_text`). `make complexity` reports cyclomatic complexity per function
  (informational).
11.2.0c **No blanket allows.** No crate-level `#![allow(...)` (the generated `ghostty-sys` bindings are the one exception); a targeted `#[allow]` needs a comment saying why.
11.2.0d **Docs.** Every module starts with a `//!` paragraph; every non-trivial pub item has a `///` line.
11.2.0e **Formatting.** `cargo fmt` clean.

### 11.2b Resource efficiency (enforced by review + the §11.3 targets)
  - Event-driven only: no polling timers. The only repeating work is the Core-Animation spinner and the Activity panel's 1 s sampler while that panel is visible (§3.15.3). Hidden tabs
    are occluded (no rendering).
  - No per-keystroke heap allocations beyond what the key event needs; reuse buffers in hot paths. Theme tokens are computed once per config/appearance change, not per draw. Sidebar row
    views are reused; no layer-backed blur.
  - Measure with 10 idle tabs: CPU < 1% averaged over 10 s with the app in the background; report RSS (`docs/perf.md`). `scripts/leak-check.sh` is the debug leak gate.

### 11.2c Testing
11.2.1 Unit: `TabStore` ops (create/close/reorder/MRU selection), `TabStatus` transitions, config parsing, state (de)serialisation + corruption handling, keybind parsing, IPC codec,
  `flaude-ctl install-hooks` merge logic (inline fixtures: empty / existing hooks / already installed).
11.2.2 Integration: socket server ↔ `flaude-ctl` round trip with a fake `TabStore`; the status-line bridge and installers in `crates/flaude-ctl/tests/cli.rs`.
11.2.3 Manual smoke checklist per milestone (`docs/manual-tests/`, see §12). Run it each release.
11.2.4 CI: **not required** — out of scope for this single-user app (decided 2026-11-26). `make check` is the gate before any change is reported done; `make ui-test` covers UI behaviour. A CI runner would only need `make check` with `vendor/.build`
  cached, should that ever change.

### 11.4 In-process input driver (debug builds)
11.4.1 Synthetic OS-level events never reach the app on the development machine (macOS Accessibility permission), so UI behaviour was verified through code paths and debug hooks, and a
  user then found a real bug (rename). Debug builds therefore include an **in-process input driver**: `FLAUDE_DEBUG_INPUT=<script file>` reads a script and posts real `NSEvent`s into
  the application's own event queue (`NSApplication.postEvent(_:atStart:)`), so mouse tracking loops, hit testing, the responder chain and key equivalents behave exactly as with a real
  user, with no OS permission and no focus stealing. Use it for any change to input handling, focus, the sidebar or menus: a debug hook calls one code path directly and proves nothing
  about AppKit dispatch.
11.4.2 **Contract** (the full command and directive list is in `CLAUDE.md`, "UI regression tests"): one command per line, `#` comments, quoted arguments keep spaces, coordinates in
  window points from the top-left. Commands: real input (`click`, `rightclick`, `move`, `drag`, `key`, `type`, `scroll`), addressing by row / title / menu item / accessibility id
  (`click-row`, `click-title`, `menu-item`, `click-id`, `set-switch`, `set-segment`, `select-popup`, `set-stepper`, `target-window`, `activate`), and `expect-*` assertions (title,
  focus, tabs, sidebar, window, config, theme background, frame, cwd, order, …). `expect-*` failures are printed to stderr and make the app exit non-zero at `quit` (required). No
  `screenshot` command. Fidelity rules (they are rules, not history): events go to the TAIL of the queue; modifier flags and characters must match what AppKit produces for real keys
  (backtab needs the Function flag and `\u{19}`); NSTableView mouse tracking needs an active key window, so such scripts declare `# needs: active-window` (run only when the user's HID
  idle time exceeds 120 s, otherwise skipped with exit status 77). Runner (`scripts/ui-test.sh`, `make ui-test`): always rebuilds the debug app; runs it with `FLAUDE_NO_ACTIVATE=1` and
  throwaway HOME/state/run/config dirs, removed on pass and kept on fail. Header directives seed the run and assert after it (`# tabs:`, `# cfg:`, `# cfg-file:`, `# ghostty-cfg:`, `#
  ghostty-theme:`, `# state-file:`, `# lock-holder: on`, `# check-file:`, `# expect-lines:`, `# cleanup:`, `# expect-state-untouched: on`, `# needs: active-window`; all listed in
  `CLAUDE.md`). Exit 0 = pass, 77 = skipped.
11.4.3 The driver is compiled out of release builds, never reads files unless the env var is set, and is documented in `CLAUDE.md` so every later agent verifies UI features with it
  instead of only through debug hooks.

### 11.3 Performance targets
11.3.1 Cold launch to an interactive shell < 400 ms (excluding the first-ever shell startup).
11.3.2 Tab switch < 16 ms.
11.3.3 10 idle tabs: < 1% CPU (10 s average) with the app in the background; 20 tabs with idle agents: < 3%. Measurements and method: `docs/perf.md`.

---

## 12. Milestones

Status vocabulary: **Done (verified)** = automated checks named; **Done, manual checks owed** = automated checks
pass, the human checklist has not been run end to end on the current build; **Planned** = not built.

### M0 — Ghostty builds and links
Status: Done (verified by `make info`, which prints `1.3.2-dev`).
- 12.0.1 Install Zig 0.16.0; `scripts/build-ghostty.sh` produces the xcframework + resources.
- 12.0.2 `ghostty-sys` compiles; a test binary calls `ghostty_init` + `ghostty_info` and prints the version.
- **Accept:** `cargo run -p ghostty-sys --example info` prints `1.3.2-dev`.
- **Exit if blocked > 1 day:** switch to the fallback (§2.3). (Not needed.)

### M1 — One window, one terminal
Status: Done, manual checks owed: parity with Ghostty.app is judged by a person (no checklist file).
- 12.1.1 NSApplication + window + `TerminalView` + one surface.
- 12.1.2 Wakeup → tick loop; resize + scale; focus; keyDown/keyUp/flagsChanged with plain text.
- 12.1.3 Close the window → quit.
- **Accept:** zsh prompt renders in the user's Ghostty theme; `claude` starts and works interactively; resizing reflows; Retina is crisp; arrow keys, ⌃C, ⌥-arrow, and Shift+Enter behave
  as in Ghostty.app.

### M2 — Tabs and sidebar
Status: Done, manual checks owed: five live sessions, hidden tabs, bell, MRU and drag reorder have no checklist file; hover: `docs/manual-tests/milestones.md` §5. Driver-verified parts: `smoke-*.ui`.
- 12.2.1 `TabStore`, sidebar list, active row, title/cwd from actions.
- 12.2.2 ⌘T/⌘W/⌘1–9/next/prev/move/rename; context menu; drag reorder; collapse sidebar.
- 12.2.3 Hidden tabs keep running (occluded); exit banner; bell status.
- **Accept:** 5 tabs each running something different (claude, codex, vim, `top`, shell); switching keeps every session intact; closing the active tab selects the MRU tab; titles update
  live.

### M3 — Input completeness
Status: Done, manual checks owed: `docs/manual-tests/milestones.md`.
- 12.3.1 Clipboard (copy/paste/OSC 52 + confirmation), mouse buttons/motion/scroll (trackpad precision), selection, URL hover + open, file drag-drop, right-click menu.
- 12.3.2 IME (`NSTextInputClient`), dead keys, emoji picker.
- 12.3.3 Find (⌘F) with Ghostty search actions.
- **Accept:** select + ⌘C copies; ⌘V of 200 lines pastes as a bracketed paste into Claude Code; Japanese IME composes inline with a correct candidate-window position; mouse works in
  vim/htop.

### M4 — Persistence, config, polish
Status: Done, manual checks owed: `docs/manual-tests/milestones.md` (state restore itself is driver-verified: `cwd-follows-cd.ui`, `pin-restore.ui`).
- 12.4.1 `state.json` save/restore; `config.toml`; config live reload; window frame restore.
- 12.4.2 Quit/close confirmations; desktop notifications from OSC 9/777; appearance switching.
- 12.4.3 `bundle.sh` → `Flaude.app`, ad-hoc signed, icon.
- **Accept:** quit with 6 tabs → relaunch restores 6 tabs (names, order, cwd, active); editing the Ghostty config changes the font live; the app launches from Finder/Dock.

### M5 — Agent status (hooks)
Status: Done, manual checks owed: `docs/manual-tests/milestones.md` (installers and protocol are unit/integration tested).
- 12.5.1 Control socket + `flaude-proto` + `flaude-ctl` (hook, tab cmds, install/uninstall-hooks).
- 12.5.2 `TabStatus` state machine, spinner/dot/check glyphs, ⌘J, dock badge, notification click-through.
- **Accept:** with hooks installed, a Claude tab shows the spinner while working, the orange dot on a permission prompt, and the check when it finishes in the background; `flaude-ctl
  hook …` run outside Flaude exits 0 instantly; uninstall restores the original `settings.json` hook set exactly.

### M6 — Sub-agents in the sidebar (done)
Status: Done (reducer verified by unit tests), manual checks owed: `docs/manual-tests/milestones.md`.
- 12.6.1 Nested child rows with the guide line for in-process sub-agents (SPEC §3.9.1–3.9.4), hook events `SubagentStart`/`SubagentStop`, `+N more` overflow, `sidebar.show_subagents`.
- **Accept:** see §3.9.6 (a)–(g), (i); manual test `docs/manual-tests/milestones.md`.

### M7 — Auto-detected agents (done)
Status: Done (classifier and layout verified by unit tests), manual checks owed: `docs/manual-tests/milestones.md`.
- 12.7.1 Zero-setup agent detection from the foreground process, marks `✻ ◇ ◆`, title cleaning, exit watching (SPEC §3.10). **Accept:** §3.10.6; manual test
  `docs/manual-tests/milestones.md`.

### M8 — Real titles and background-aware status (done)
Status: Done (installers, bridge and reducer verified by tests), manual checks owed: `docs/manual-tests/milestones.md`.
- 12.8.1 Status-line bridge for the session title (§3.11), `Stop` background tasks and interrupts (§3.12), experimental title status and calibration log (§3.13). **Accept:** §3.11.5,
  §3.12.5, §3.13.3; manual test `docs/manual-tests/milestones.md`.

### M9 — Tabs that agents open themselves
Status: Done (verified by unit tests and `pin-restore.ui`), manual checks owed: `docs/manual-tests/milestones.md`.
- 12.9.1 `flaude-ctl tab new` with parent, `--run`, `--no-parent`; `parent_tab_id` / `run` in the protocol; `FLAUDE_PARENT_TAB_ID` in the new shell; parent model in `TabStore`; nested
  real-tab rows with the guide; close/promote, sibling-only reordering, **Detach from Parent**; persistence of `parent_id` (SPEC §3.9.5).
- 12.9.2 Pure layout and store logic fully unit-tested; README and `docs/manual-tests/milestones.md`.
- **Accept:** (a) from inside tab A, `flaude-ctl tab new --run "echo hi"` creates a tab nested under A (guide and elbow as in the mock) that prints `hi`, with cwd = A's cwd; (b)
  `--no-parent` and calls from outside Flaude create top-level tabs; unknown parent creates a top-level tab; (c) a tab spawned from a nested tab attaches to the top-level ancestor; (d)
  closing A promotes its spawned tabs to top level at A's position; (e) ⌘⌥↑/↓ and drag move among siblings only, a root moves with its children, **Detach from Parent** promotes; (f)
  quit and relaunch restores nesting when both tabs are restored; (g) ⌘1..9 and ⌃Tab follow sidebar order including nested tabs; (h) a spawned tab running a (fake) agent gets its own
  mark, title and status; sub-agent rows of the parent render below its spawned tabs; (i) `--run` input over 4 KiB or with control characters is refused; (j) `make check` passes, idle
  CPU < 1% with 10 tabs of which 4 are nested.

### M10 — Rename that works, Settings window, Activity panel
Status: Done (verified by `rename*.ui`, `settings*.ui`, `activity*.ui`), manual checks owed: `docs/manual-tests/milestones.md`.
- 12.10.1 In-process input driver (§11.4) with a script runner and regression scripts checked into `scripts/ui-tests/`; rename fixed and covered by those scripts for all three entry
  points (§3.4.8).
- 12.10.2 Settings window (§3.14, trimmed by M11): appearance mode, light/dark themes, sidebar, tabs, notifications, footer buttons; comment-preserving config writes; gear and ⌘, open
  it.
- 12.10.3 Activity panel (§3.15): app and per-tab CPU and memory, on-demand sampling only.
- **Accept:** §3.4.8 (driver-verified), §3.14.6 (a)–(i), §3.15.4 (a)–(g); manual tests `docs/manual-tests/milestones.md`.

### M11: trimmed Settings, working theme switch, terminal header title
Status: Done (verified by `theme*.ui`, `header*.ui`, `settings-*.ui`), manual checks owed: `docs/manual-tests/milestones.md`.
- 12.11.1 Settings trimmed to the §3.14.2 list (fits without scrolling); `custom_themes` removed from the UI.
- 12.11.2 Light/Dark mode visibly changes the terminal even when the user's Ghostty theme is the same for both sides (§3.14.3 resolution rules); Light and Dark theme pop-ups always
  shown.
- 12.11.3 Terminal header title (§3.2.5): the active tab's title in the 44 pt header row above the terminal.
- **Accept:** §3.14.6 (a)-(i) as amended, §3.2.5 verified with driver checks and light/dark screenshots; manual test `docs/manual-tests/milestones.md`.

### M12 — Tab colours, pinned tabs, owner-only session
Status: Done (verified by `color*.ui`, `pin*.ui`, `guest-instance.ui`), manual checks owed: `docs/manual-tests/milestones.md`.
- 12.12.1 Tab colours (§3.16): palette tokens, assignment, Color menu, accents in row and header, `tab_colors`.
- 12.12.2 Pinned tabs (§3.17): model, pinned group and divider, pin/unpin (menu, ⌘⌥P, context menu, `flaude-ctl`), restore rules, **Reopen tabs on launch** in Settings.
- 12.12.3 Instance ownership (§3.17.4): `flock` on `instance.lock`; owner restores and saves, guests start fresh and never touch `state.json`.
- **Accept:** §3.16.5 (a)-(g), §3.17.7 (a)-(i); manual test `docs/manual-tests/milestones.md`.

### M13 — Live sessions that survive a restart (Dropped)
Status: **Dropped by the owner on 2026-11-26.** A spike proved the approach works (a per-tab session host, about 2 MB each), but detached sessions that outlive the app would leave stale shells and programs to find and clean up, which cuts against the calm single-focus product (§1.2). Nothing was built and the prototype was removed.
- 12.13.1 Spike and design note: done, kept as a record only.
- 12.13.2 Decision: not built.
- 12.13.3-12.13.11 Withdrawn with the decision (product crate, surface wiring, registry, detection, stable socket, Settings switch, hardening, acceptance and limits).
- Restart behaviour is unchanged: the tab list is restored with fresh shells (§8.1, §3.17.5).

### M15 — Worker jobs
Status: Done (verified by unit and integration tests: the state table, the chaos kills at the four seam points, the cap, the grace, the close-on-exec proof, 50 simultaneous spawns and the end-to-end orchestrator loop in `crates/flaude-ctl/tests/jobs.rs` and `orchestration.rs`; the sidebar states by `worker-job-states.ui`, `worker-job-prune.ui`), manual checks owed: `docs/manual-tests/milestones.md` (real OpenCode/Cursor/Claude workers, five at once, a closed worker tab, a kill -9'd wrapper, quit and relaunch with a stale job).
- 12.15.1 `flaude-ctl spawn/wait/jobs/kill` and the `run-job` wrapper (§3.19.1–3.19.5): job folders (0700), the harness table from `[workers]`, the pid-free state machine (`status` / `flock` / 30 s grace), `wait` woken by FSEvents, the wrapper's exit and the grace deadline, the running cap, 7-day prune at launch.
- 12.15.2 The app side (§3.19.6, §3.19.7): nested worker tabs whose rows show the job state (computed from the same pure state machine over the folder), notifications on active → ended, boot prune; driver commands `job-fake`, `expect-job-state`, `expect-job-folder`.
- 12.15.3 Orchestrator-facing docs (§3.19.9): `docs/ORCHESTRATION.md` (paste text + setup), a README section, and the end-to-end loop test (`spawn` → the tab's `run-job` by hand → `wait` → `result.md` → `jobs` → `kill` on a running job).
- **Accept:** §3.19.10 (every state-table row, chaos kills ending in the right state within a bound, 50 distinct ids, the sixth refused, a clear error on a read-only root, no child can inherit the lock descriptor), the driver script through the real sidebar, `docs/manual-tests/milestones.md`.

### Later (not v1)
- Tab groups/sections in the sidebar.
- Dropped by decision (2026-11-25): split panes, multiple windows, Codex/Gemini adapters.

---

## 13. Risks
| Risk | Likelihood | Mitigation |
|---|---|---|
| libghostty embedding API changes / undocumented behaviour | Medium (mitigated: pinned commit in daily use since M0) | Pin the commit; read Ghostty's own `macos/Sources/Ghostty/SurfaceView_AppKit.swift` and Legacy's `GhosttySurfaceView.swift` as references; keep FFI isolated |
| Link errors (frameworks, C++ runtime, symbol clashes) | Mitigated (M0 done, §4.2.1d) | M0 is dedicated to this; copy the link settings from Ghostty's Xcode project |
| Key handling edge cases (key equivalents, IME, dead keys) | High (reduced: driver scripts cover key equivalents; IME/dead keys still manual, §M3) | Port the event flow from Ghostty's SurfaceView 1:1; M3 has an explicit manual test matrix |
| Zig toolchain drift | Low | Version check in the build script; fingerprinted cache |
| Fork (`supabitapp/ghostty`) disappears | Low | Keep our own mirror of the pinned commit; the upstream ghostty-org tag is a plan B (verify that `SHELL_READY` / `command_wrapper` fields are fork-only and unused) |
| objc2 API churn | Low | Pin minor versions in `Cargo.lock` |

---

## 14. Open Questions
All resolved; the numbers stay for the citations.
14.1 ~~App name / bundle id~~ — **Resolved:** "Flaude" / `dev.flaude.app`.
14.2 ~~Which Ghostty to pin~~ — **Resolved:** `supabitapp/ghostty@c6b6c2c` (known-good with Legacy).
14.3 ~~Closing the last tab~~ — **Resolved (2026-11-25):** opens a fresh tab (`close_last_tab = "new_tab"`).
14.4 ~~Hooks~~ — **Resolved (2026-11-25):** Claude hooks only via the explicit command; no first-launch prompt.
14.5 ~~Split panes~~ — **Resolved (2026-11-25):** not wanted.
14.6 ~~Multiple windows~~ — **Resolved (2026-11-25):** not wanted.
14.7 ~~Pinned tabs keep processes?~~ — **Resolved (2026-11-25):** pinned tabs are directory-only.
14.8 ~~Live sessions~~ — **Resolved (2026-11-26):** rejected, M13 dropped (stale sessions would pile up).
