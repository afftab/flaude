# M10 — Renaming a tab

The automated regression scripts (`scripts/ui-tests/rename-*.ui`, `make ui-test`) already drive
every entry point with real events. This checklist is for a human sanity pass against your
normal app — mostly things a script cannot feel (cursor, selection, immediate feel).

## 1. The three entry points open the inline editor

1. **⌘⇧R** with any tab active.
2. **Double-click** on the tab's title text (not the whole row: a single click selects).
3. Right-click the row → **Rename** (or the Shell ▸ **Rename Tab** menu item).

Expect each time: the row's title becomes an inline text field with the current title selected,
the caret in it, and the sidebar stays put (no relayout beyond the field). ⌘⇧R also reveals the
sidebar first when it is collapsed.

## 2. Commit and cancel

1. Type a new name, press **Return**: the row shows the new name; focus returns to the terminal
   (type and see it reach the shell).
2. Open the editor again, edit, press **Esc**: the old name stays, focus back on the terminal.
3. Open the editor, click elsewhere in the window (e.g. the terminal): commits, not cancels.
4. Open the editor, clear all text, commit: the custom title is gone — the row falls back to the
   agent/terminal/directory title it had before the rename.
5. Whitespace-only input counts as empty (trimmed).

## 3. While editing

- Typing, arrows, Home/End, and ⌘A behave like a normal text field; the terminal must not
  receive any keystroke while the field is open.
- The editor must not close by itself right after opening (that was the original bug: the title
  flashed and reverted).
- Switching tabs with ⌘1/⌘2 while editing commits the rename first.

## 4. It sticks

- A rename survives tab switching, ⌘W of other tabs, hide/show of the sidebar (⌘B), and
  quit/relaunch (with `restore_tabs = true`).
- `flaude-ctl tab list --json` shows the custom title for the renamed tab.
- An agent starting or exiting later in that tab does not clobber the rename (a rename wins over
  agent and terminal titles).
