# M9 — Tabs that agents open themselves

Everything here runs against your normal Flaude app. No fake inputs needed for the happy path;
`flaude-ctl` is the same binary the agents use.

## 1. Spawn a tab from inside a tab

1. Open Flaude, note the first tab (call it A). Run in A:
   ```sh
   flaude-ctl tab new --run "echo hi; sleep 30"
   ```
2. Expect: a new 40 pt row **nested under A**, with the guide line and an elbow into the row's
   first line; selecting it shows `hi` followed by the running `sleep`.
3. Check the cwd was inherited: the spawned tab's title/path shows A's working directory
   (`flaude-ctl tab list` prints it; the reply of `tab new` is the new tab id).
4. `flaude-ctl tab list --json`: the new tab has `"parent_id": "<A's id>"`, and A does not.

## 2. A real agent spawning a helper tab

1. In tab A start a real agent (Claude Code) and ask it: "open a helper tab running
   `sleep 60` using flaude-ctl, then continue".
2. Expect: the helper appears nested under A exactly like above, with the same guide; the
   agent tab keeps its own mark/title/status and nothing rolls up to A.

## 3. Closing the parent promotes the children

1. With A having one or two spawned tabs, close A (⌘W or the row's ×).
2. Expect: the spawned tabs become top-level rows at A's former position, in their existing
   order; the guide disappears; their terminals keep running.

## 4. Detach from Parent

1. Right-click a spawned tab's row.
2. Expect: **Detach from Parent** is enabled (greyed out on top-level rows). Choose it: the
   tab becomes a top-level row placed right after its former parent.

## 5. ⌘1–⌘9 order

1. With tabs `[A, A's child, B]`, hold ⌘ to show the number hints: A=1, the child=2, B=3.
2. ⌘2 selects the spawned tab; ⌃Tab cycles A → child → B.

## 6. Quit and relaunch restore

1. Quit Flaude (⌘Q) with a nested pair; relaunch.
2. Expect: the pair is nested again (the guide returns). A state file whose parent tab was not
   restored (e.g. hand-edited) restores the child at top level.

## 7. Drag among siblings

1. Give A two spawned tabs; drag the second above the first: allowed.
2. Try to drag a spawned tab below the last root: not allowed (no drop).
3. Drag a root tab above another root: the whole group (root + children) moves.

## 8. Refusals

```sh
flaude-ctl tab new --run "$(python3 -c 'print("x"*5000)')"   # refused: over 4 KiB
flaude-ctl tab new --run "$(printf 'echo\rhi')"              # refused: control character
```

Both fail before contacting the app with a clear error; the app refuses the same input sent
raw to the socket.
