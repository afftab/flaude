# Sidebar rows (owner checklist)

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
