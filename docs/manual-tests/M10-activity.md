# M10 — Activity panel (SPEC §3.15)

The automated scripts (`scripts/ui-tests/activity-*.ui`, `make ui-test`) already drive the
open/close paths, real CPU and memory loads, and the row layout. This checklist is for a
human pass on what a script cannot feel.

## 1. Opening and closing

1. **⌘⌥M** opens the panel; View ▸ **Activity** too, and the sidebar gear's right-click menu
   (**Activity…**). There is no Settings-window button for it since M11 (§3.14.2, §3.15.1).
   Opening twice focuses, never duplicates.
2. **Esc** closes it; ⌘W closes it while the panel is key. The main window keeps running.
3. While closed, the panel must cost nothing (no sampling); open, it stays a few percent of
   one core in a release build (`docs/perf.md` has the numbers).

## 2. What the rows show

1. With tabs running shells, each row shows that tab's foreground process tree CPU and
   memory; the order matches the sidebar, sub-agent rows are indented under their tab, and
   the numeric columns keep their edges (tabular figures).
2. Run `yes > /dev/null` in one tab: its row climbs to ~100% of one core and the Total
   climbs with it; press ⌃C and the row falls back to ~0.
3. Allocate memory in a tab (e.g. `python3 -c "b = bytearray(200_000_000); input()"`): its
   row and the Total grow by ~200 MB while it runs.
4. An app running claude/codex in a tab shows the agent's processes in that tab's row, not
   in a separate one.

## 3. Refresh and honesty

1. Values tick about once a second while the panel shows and freeze when it is closed
   (reopen and they resume).
2. The panel is a small floating panel with its own title bar; it never covers the sidebar
   or steals the terminal focus permanently.
3. Closing the main window closes the panel with it (the app cannot linger with only the
   panel open).
