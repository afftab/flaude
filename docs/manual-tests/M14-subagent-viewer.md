# Sub-agent viewer (owner checklist)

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
