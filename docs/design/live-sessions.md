# Live sessions that survive an app restart (M13) — design note

**Status: REJECTED on 2026-11-26 (SPEC §12.13). Kept as a record; nothing was built and the prototype was removed.** Reason: detached sessions that outlive the app would pile up as stale sessions.

Original status: spike + design only, no product code (SPEC §12.13.1). Evidence: the throw-away
prototype in `prototypes/session-host/` (6/6 machine-verified demo checks) and the libghostty
research in the task report, which cites file and line for every claim used below.
Audience: the owner. The summary needs no terminal internals; the rest is the engineering detail.

## Summary — recommendation first

**Go.** Build **option (a), a dtach-style relay**, as an **opt-in switch that is OFF by default in v1**.

What you will see when it is on:

- You quit Flaude (⌘Q). If any tab has a live session, the quit dialog offers
  **Quit and keep sessions** (default), **Quit and end sessions**, and **Cancel**.
- You relaunch Flaude. The same tabs come back, in the same order, with the same titles,
  directories and colours — and the same shells and programs still running in them: a Claude
  Code session, a dev server, vim, a long build. Each screen repaints and you continue where
  you left off.
- Scrollback after a relaunch is "everything the session printed in its last 1 MiB of output"
  (roughly ten thousand lines at 80 columns), not the full history from before the quit.
- Closing a tab still ends its program, exactly as today. Pinned tabs never keep a session;
  they stay directory bookmarks (SPEC §3.17.1).
- With the switch off, nothing changes: no extra processes, fresh shells after a restart.

Why this option: it is the only one that works with libghostty **as shipped**. The vendored fork
already has the exact hook a multiplexer needs: `command_wrapper` puts a tiny program in front of
the shell command Ghostty itself builds (`include/ghostty.h:509-524`, `src/termio/Exec.zig:831`,
`wrappedCommandArgs` Exec.zig:2102-2115). Ghostty keeps choosing the login shell and keeps its
shell integration; we only move ownership of the PTY into a small per-tab host process. The
prototype proved the hard parts: reattach to the same shell pid, full-screen repaint, 5000/5000
lines of history replayed, resize while detached, survival of `kill -9` and SIGHUP, and an idle
cost of **2.1–2.2 MiB RSS and 0.00 s CPU per host over 30 s** (20 hosts ≈ 43 MiB), which meets the
"< 5 MB, 0% CPU" target for the host itself. The shell and its programs cost what they cost
today.

A second experiment ran the attach client by hand inside a real debug Flaude tab (product code
untouched): the session survived the app quit, the same shell pid answered after a relaunch, vim
and keys worked, OSC titles passed through, and the surviving shell's stale `FLAUDE_SOCKET` was
captured — it still points at the old app's socket, which no longer exists (Step 3, §2.1).

Price: about seven agent runs to ship (plan in §7), one extra small binary in the app bundle, and
the limits listed in §7. None of them is a blocker for an opt-in v1.

## How it works in one picture

```
Flaude tab (a Ghostty surface)              session host (one per live tab; outlives Flaude)
┌─────────────────────────────┐            ┌───────────────────────────────────────────┐
│ Ghostty's PTY               │            │ the host's PTY (the shell's terminal)     │
│  attach client  ◄─────────► │ unix socket│ login shell ── claude / vim / dev server  │
│  surface command =          │ 0600, one  │   ▲                                       │
│  flaude-session attach <id> │ per tab    │   └ raw output ring (1 MiB) + mode tracker│
└─────────────────────────────┘            └───────────────────────────────────────────┘
  quit Flaude → the client gets SIGHUP and exits; the host and the shell keep running
  relaunch    → a new client connects, replays the ring, the program repaints
```

- Ghostty builds its command exactly as today (`/usr/bin/login -flp user /bin/bash … -c
  "exec -l zsh"`, with the shell-integration environment). Because of `command_wrapper`, the
  process it spawns is `flaude-session attach <tab-id> /usr/bin/login …`, and that client hands
  the unchanged command, environment and working directory to the host.
- The host owns a PTY, runs that command as a login shell, records every output byte into a
  bounded ring (1 MiB default), snapshots the terminal modes every 32 KiB, and serves one unix
  socket. It never exits because a client went away.
- On attach the host replays the ring from its oldest snapshot, restores the modes that were set
  before the first replayed byte, then forces a repaint (SIGWINCH: a one-row size toggle for
  40 ms when the size did not change) and switches to the live stream.
- On app quit the client exits on SIGHUP/EOF without telling the host to end anything. On tab
  close Flaude tells the host to kill the session first, then closes the surface.

## 1. Architecture options

| Option | What it is | Verdict |
|---|---|---|
| **(a) dtach-style relay** | Surface runs a tiny attach client; a detached host owns the PTY and the shell; raw ring + mode tracker; replay on attach | **Recommended.** Works with the fork as-is; Ghostty keeps the shell, shell integration and OSC handling; proven by the prototype. |
| (b) VT state machine in the host | Host links libghostty-vt (or a Rust vt crate), keeps a serialised screen + scrollback, sends a snapshot on attach | Feasible but worse for v1: libghostty-vt is built in the tree but documented "incomplete, work-in-progress… not yet stable" (`vendor/.build/ghostty/include/ghostty/vt/vt.h:1-10`); a snapshot loses real scrollback history; every OSC (title, cwd, marks, notifications, clipboard) must be re-emitted explicitly or shell integration breaks; much more code. Keep as a later upgrade if the repaint limits in §2 bite. |
| (c) External-PTY backend in libghostty | Flaude owns the PTY fd; a host keeps it; libghostty gets bytes from us | Does not exist: `src/termio/backend.zig:15` is `pub const Kind = enum { exec };` and the surface API has no way to inject an fd or a write callback. It means patching the pinned fork and rebuilding libghostty — the cleanest long-term design, but the largest risk and a maintenance fork diff. Not for v1. |
| (d) tmux / zellij control mode | Use a real multiplexer as the host | Reject: an extra dependency to bundle and update; their key handling and prefix keys replace Ghostty's; their status bar and emulation change the look and feel; their scrollback model is not Ghostty's; and we would still need an attach client per tab. |
| (e) Other ideas checked | Re-exec the app as its own host; `ghostty_surface_read_text` to restore a screen; replay of recorded input | No: read_text is read-only and cannot write a screen back; input recording is not a terminal state. Nothing better than (a) was found. |

### 1.1 Why the fork's `command_wrapper` is the right seam

- It is an argv **prefix** in front of the command Ghostty derived, not a replacement
  (`args = wrapper ++ base_args`, Exec.zig:831). The shell-integration environment, `TERM`,
  `TERM_PROGRAM`, `PWD`, `ZDOTDIR` and `GHOSTTY_SHELL_FEATURES` are prepared before the child is
  spawned, so the attach client inherits them unchanged and passes them to the host.
- The PTY is switched to raw mode **before** the child is spawned when a wrapper is set
  (`configurePtyForCommand` Exec.zig:1254-1264, test "command wrapper PTY is raw before spawn",
  Exec.zig:2196). That is exactly what a byte-transparent relay needs.
- The fork's own unit test for the feature is literally a multiplexer attach command:
  "Surface command wrapper owns and inherits Zmx argv shapes" with `/tmp/zmx attach <uuid>`
  (embedded.zig:820-830). The hook was added for this use case and is tested in-tree.
- One trap: the wrapper is inherited by surfaces created through
  `ghostty_surface_inherited_config` (embedded.zig:864-884, 1674). Flaude must set it explicitly
  for every surface (spawned tabs, M9), never rely on inheritance, or a new tab would attach to
  its parent's session.

### 1.2 The pieces

- `flaude-session` — one small binary, shipped in `Contents/MacOS/` next to `flaude-ctl`:
  `attach` (what a surface runs), `host` (the daemon), plus `query`, `list`, `kill` for the app
  and `flaude-ctl`. Same binary so the client can spawn its host without knowing an install path.
- Socket: `~/Library/Application Support/Flaude/run/sessions/<tab-id>.sock`, directory 0700,
  socket 0600. If the run-dir path exceeds macOS's ~104-byte socket limit, the same fallback as
  §7.5.1 (`/tmp/flaude-<uid>/sessions/…`).
- Protocol: small frames over the socket (`HELLO`, `INPUT`, `RESIZE`, `OUTPUT`, `QUERY`/`REPLY`,
  `ENDED`, `DETACH`, `KILL`, `REPLAY_DONE`), as in `prototypes/session-host/src/protocol.rs`.
- Ring: 1 MiB of raw output, mode snapshot every 32 KiB, replay from the oldest snapshot still
  covered. Configurable later; 1 MiB is about 10k lines at 80 columns.

## 2. Fidelity after reattach

| Aspect | What the user sees | Evidence |
|---|---|---|
| Scrollback | The last 1 MiB of raw output replayed into the new Ghostty surface. Ghostty's own scrollback limit applies on top. History older than the ring is gone. | Check 3: a program printed 5000 lines (29 KB), detach, reattach → 5000/5000 lines replayed. |
| Alternate-screen programs (vim, less, htop, Claude Code's TUI) | The host's tracker restores alt-screen, cursor visibility/style, app cursor/keypad, mouse modes, bracketed paste, focus events, scroll region, charsets and the last SGR; then SIGWINCH forces a redraw. | Check 2: vim, `G` to the last line, detach, reattach → alt screen re-entered and the last line is on screen. |
| Colours, styles, wide and combining characters | Exact: the relay is byte-transparent and nothing is re-encoded, so Ghostty renders exactly what the program emitted. | Raw ring design; no VT re-encoding in the path. |
| Cursor and modes set before the oldest snapshot | Modes are restored; the cursor **position** is not (the tracker is not a full emulator). In practice the SIGWINCH redraw fixes it. | `tracker.rs` header: "not a terminal emulator… SGR is remembered as the last complete CSI … m, an approximation". |
| Resize while detached | The host keeps the last size; the new client's size is applied and the program gets SIGWINCH. | Check 4: 80×24 → detach → attach at 120×40 → `stty size` = `40 120`, host `cols=120 rows=40`. |
| Programs that ignore SIGWINCH | The screen stays as the replay left it until the program next prints. | Inherent to raw replay; noted as a limit. |
| Terminal queries answered before the ring | A program that queries the terminal (DA, cursor position) may get a fresh answer at attach, because the query is replayed but the old response is not in the ring. | Inherent to raw replay; noted as a limit. |

### 2.1 What the real integration proved (Step 3)

The attach client was run by hand inside a debug Flaude tab (product code untouched), the app
was quit, relaunched with the same dirs, and the session reattached. 24/26 machine-verified
checks passed; the two failed checks are the OSC 7 cwd gap and the quit-while-attached timeout,
both explained below (the other rows are observations, not failed checks).

| Check | Result |
|---|---|
| Attach by hand, session starts, `sleep 300 &` alive | PASS |
| App quit → host, shell and `sleep` survive; same shell pid after relaunch | PASS (99046 → 99046) |
| Keys and vim before and after the restart | PASS (`vim.txt`, `vim2.txt`) |
| OSC 0 title through the relay (fake full-screen agent) | PASS (`expect-title` in both phases) |
| Tab UUID stable across the restart | PASS (`FLAUDE_TAB_ID` == restored tab id) |
| Explicit detach (`^\`): termios restored, outer shell works | PASS (`stty -g` identical before/after) |
| Stale `FLAUDE_SOCKET` in the surviving shell | CONFIRMED: `run/flaude-<old-pid>.sock`, file gone, new app pid differs |
| OSC 7 → tab cwd | GAP: the embedded apprt never emits `GHOSTTY_ACTION_PWD` (pre-existing); use the host's `fg_cwd` for live sessions |
| Mouse | GAP: driver mouse events need a real key window; user was active, `FLAUDE_NO_ACTIVATE=1` |
| Quit while attached | GAP in the hand-run setup: app waits for the shell, the shell for the client, the client for EOF. With `command_wrapper` the client is Ghostty's direct child and gets SIGHUP. |
| First keystrokes after reattach | Can be lost (first `echo $$` after reattach never ran, the second did); do not send input until the replay is done |

## 3. Everything that reads the PTY from outside

| Consumer | Today | With the relay | Design |
|---|---|---|---|
| **Agent detection** (§3.10) | `ghostty_surface_foreground_pid` = `tcgetpgrp` on Ghostty's PTY (`pty.zig:271-290`), then `process::describe` + `classify` | The foreground of Ghostty's PTY is the **attach client**, so detection would never fire | The host calls `tcgetpgrp` on **its** PTY and reports `fg_pid` (`QUERY state` already returns `fg_pid`, `fg_exe`, `fg_cwd`); the host also sends an unsolicited `FG_CHANGED` frame when it changes. Flaude reuses `describe` + `classify` unchanged. |
| **Exit watching** | GCD `DISPATCH_PROC_EXIT` source on the foreground pid | Same, but on the host's `fg_pid` (or the shell pid) | Same code, new pid. |
| **OSC: title, cwd (OSC 7), marks, notifications (OSC 9/777), progress (OSC 9;4), clipboard (OSC 52)** | Ghostty parses the output stream (`ghostty/callbacks.rs`) | Unchanged while attached: the relay is byte-transparent. On reattach they are replayed, so titles and cwd come back. | Strip **OSC 9, 777 and 52** from the *replay* only (the tracker already scans the stream): otherwise every relaunch would replay old notifications and clobber the clipboard with an old OSC 52. Titles, cwd and marks stay. **cwd caveat:** Flaude handles `GHOSTTY_ACTION_PWD`, but the embedded apprt never emits it today (Step 3), so the tab cwd does not follow OSC 7 even without a relay; for live sessions take it from the host's `fg_cwd` (already in `QUERY state`) until that effect is wired. |
| **Shell integration** (OSC 133, ZDOTDIR, `GHOSTTY_SHELL_FEATURES`) | Injected by Ghostty before the child is spawned | Unchanged: the client inherits it and the host runs the same login shell | Nothing to do; verify with a ui test. |
| **`FLAUDE_SOCKET`** | `flaude-<pid>.sock` (`crates/flaude-proto/src/paths.rs:22`) | A surviving shell holds the **old** app's socket path; `flaude-ctl hook` silently exits 0 when the connect fails (`crates/flaude-ctl/src/hook.rs:224`) | Set `FLAUDE_SOCKET` to a **stable symlink** `…/run/flaude.sock` → `flaude-<pid>.sock`, recreated by the owner at launch; `hook` also falls back to a lookup by `FLAUDE_TAB_ID` through `live_sockets_both` (`paths.rs:122`). Guests never write the symlink. |
| **Exit banner** (§3.5.3) | `SHOW_CHILD_EXITED` of the surface | It is the attach client's exit | The client exits with the shell's status **only** when the session really ended; on detach it exits 0 and the surface is being torn down anyway. `exit` in the shell still shows the banner and ⏎ starts a fresh session. |
| **Busy confirmation** (§9.3.1) | `ghostty_app_needs_confirm_quit` sees a live process in the PTY | It would see the attach client, which is always alive while attached → always "busy" | Drive it from host state: busy = `fg_pid != shell_pid` (or the shell has children). `QUERY state` already reports `alive`, `fg_pid`, `attached`, `alt_screen`. |

## 4. Lifecycle

- **Who starts a host:** the attach client, on first connect. It passes the command, environment
  (inherited, never serialised to disk) and cwd. If the socket already answers, it just attaches.
- **Who stops it:** `KILL` from Flaude on tab close; the shell exiting on its own; "Quit and end
  sessions" from the quit dialog (kill all hosts of this instance's tabs). The host must kill the
  **whole process group** (SIGHUP, then SIGKILL after a short grace period) and reset the child's
  signal dispositions before exec (SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGPIPE to default): the
  prototype's first KILL path only notified clients and left the shell alive, and a shell that
  inherited the host's ignored SIGHUP survived the host. Both are fixed in the prototype.
- **App quit:** default **detach all** (clients exit on SIGHUP; hosts and shells survive). The
  dialog offers **Quit and keep sessions** (default) / **Quit and end sessions** / **Cancel** when
  at least one live session exists; otherwise ⌘Q quits as today.
- **App crash:** hosts survive (own session, SIGHUP ignored — proven by check 5). On the next
  launch the owner reconnects.
- **The attach client must be Ghostty's direct child** (that is what `command_wrapper` gives)
  and must exit on SIGHUP while blocked in a read; the prototype's loop polls every 100 ms, so a
  signal is noticed. In the hand-run experiment the client was a child of the tab's shell and
  quitting while attached deadlocked (app waits for the shell, shell for the client, client for
  EOF; the app hit the 150 s timeout). That is an artifact of running the client by hand, but the
  product must have a quit-while-attached ui test.
- **Host crash:** its PTY master closes, the shell gets SIGHUP and the session ends. A watchdog
  is out of scope for v1; the app shows a normal exited surface.
- **Logout / reboot:** user-session processes die, so sessions die. Leftover sockets are removed
  at the next launch (connect fails → unlink).
- **Orphan cleanup at launch (owner only):** for each socket in the sessions dir, `QUERY` it:
  dead → unlink; alive but its tab is not in `state.json` (or the tab has no `session` field) →
  `KILL` and unlink. A session the user kept is referenced by `state.json`, so it survives.
- **Close tab:** kill that tab's host first, then free the surface. No surprise survivors.
- **Max sessions:** cap at **40 hosts** in v1 (about 90 MiB of hosts, plus whatever the shells
  use). Beyond the cap a new tab runs a fresh shell and a notice says why.
- **Idle cost:** measured 2192 KiB RSS and +0.00 s CPU over 30 s for one host; 20 hosts
  2.1–2.2 MiB each, ~43 MiB total. The host is `poll()`-driven with no timers (only the 40 ms
  resize toggle after an attach). Target < 5 MB and 0% CPU: met for the host; the shell and its
  programs cost the same as today.
- **macOS specifics:** the host double-forks and calls `setsid`, so it is reparented to launchd
  and survives the app; SIGHUP is ignored. No LaunchAgent is installed (no file in
  `~/Library/LaunchAgents`, no sudo). App Nap does not apply to a poll-driven daemon with no
  timers; sleep is fine (the host blocks in `poll`). Gatekeeper: the binary lives inside the
  ad-hoc-signed bundle and `command_wrapper` uses its absolute path, so no `PATH` lookup.

## 5. Security

- Sockets are **0600** in a **0700** directory owned by the user; `connect` is the only
  authentication, so only the same uid can attach (same as the control socket, §7.5.1).
- **No network** at any point: one unix socket per session, no listener on any TCP port.
- A rogue local process of the same user can already read and write the terminal today (same
  uid, same session); the relay does not widen that boundary. It does add one new same-uid
  capability: connecting to a session socket and injecting input. That is equivalent to what the
  same user could already do through the app or the PTY.
- Environment: the host inherits the shell's environment in memory, exactly as the shell does
  today; it is never written to disk or logged. The command line carries only the login-shell
  command, never secrets.
- The sessions directory inherits the run dir's ownership checks (real directory, owned by the
  current uid, mode 0700; a symlink or foreign-owned directory is refused, as §7.5.1 does for
  the control socket).

## 6. Interaction with M12

- **Pinned tabs stay directory-only** (SPEC §3.17.1): a pinned tab never gets a host, always a
  fresh login shell in `pin_cwd`. The restore code already treats pinned tabs separately.
- **Owner / guest:** only the instance that holds `instance.lock` (the owner) restores tabs, so
  only the owner attaches. A **guest never attaches, never kills and never lists hosts**: its
  surfaces run without `command_wrapper`, and the session registry is initialised only by the
  owner. When the owner quits, a running guest does not take over (§3.17.4).
- **Settings:** one switch in group **Tabs**, **Keep sessions running when Flaude quits**
  (`[general] keep_sessions`, default **false**). Recommended default: **off** in v1 — the
  feature is optional by SPEC §1.2.3 and the limits in §7 are real; a user who wants it flips
  one switch. Per-tab opt-in can come later.
- **`state.json`:** each tab gains `"session": "<uuid>"`, present only while a host exists for
  it. It reuses the tab UUID as the session key, so no second id to keep in sync. `version`
  stays 1; old files load unchanged; unknown fields are ignored (§3.17.6).

## 7. Size, risk and plan

### 7.1 Ordered implementation plan (about one agent run each)

1. **Product crate** `crates/flaude-session`: move the prototype (host, attach, protocol, pty,
   tracker), add the `FG_CHANGED` frame and OSC-9/777/52 stripping from replay, port the demo
   checks into integration tests. No product wiring yet.
2. **Surface wiring:** set `command_wrapper` per surface (never inherited), pass the sessions dir
   and tab id, raw-mode handling, detach on SIGHUP/EOF, exit status mapping, and no input sent
   until the replay is done. UI tests with a fake shell: type, resize, detach, reattach, and
   quit-while-attached (the hand-run experiment deadlocked there).
3. **Session registry and lifecycle:** sockets dir, owner-only start/restore, close-tab kill,
   quit keep/end, orphan cleanup, the 40-host cap, `session` in `state.json`.
4. **Detection and busy state:** `FG_CHANGED` → `describe`/`classify`, exit watch on the host's
   pid, busy confirm from host state, exit banner, and the tab cwd from the host's `fg_cwd`
   (the embedded apprt does not emit `PWD` for OSC 7 today).
5. **Stable control socket:** `flaude.sock` symlink, `hook` fallback by tab id, `flaude-ctl`
   after a restart.
6. **Settings switch and docs:** the switch in Settings, SPEC §12.13 rewrite, manual test
   `docs/manual-tests/M13.md`, ui tests including an active-window mouse test; decide whether
   to wire the terminal's `pwd_changed` effect (a separate small fix).
7. **Hardening:** leak check, 20-host idle measurement, socket-dir security review, App Nap and
   sleep test, packaging (binary in the bundle, codesign).

### 7.2 What could fail

- `command_wrapper` inheritance on spawned tabs (must be overridden per surface).
- A program that does not redraw on SIGWINCH shows a stale screen until it prints again.
- Replay of old OSC notifications/clipboard writes if they are not stripped (mitigation above).
- A 1 MiB replay burst through Ghostty's parser: measure; the prototype's replay is queued
  before live output and handles `EAGAIN`, so ordering is safe.
- Host crash loses the session (no watchdog in v1).
- The fork feature could change on a future vendored update: it is unit-tested in-tree, and the
  spike's tests would catch a regression.
- 40 hosts ≈ 90 MiB plus shells; acceptable, but the cap and the idle numbers must be rechecked
  on a real machine.
- Keystrokes sent in the first moments after a reattach can be lost (observed: the first
  `echo $$` after reattach never ran, the second did). Do not send input until the replay is
  done, or queue input during the replay.
- Quit while attached can deadlock if the client is not Ghostty's direct child and does not
  exit on SIGHUP (observed in the hand-run setup: app waits for the shell, the shell for the
  client, the client for EOF). With `command_wrapper` this is fixed by construction, but it
  needs a quit-while-attached ui test.
- The tab cwd does not follow OSC 7 today (the embedded apprt never emits the PWD action), so
  live sessions must take the cwd from the host's `fg_cwd`; a plain tab has the same gap.
- Mouse reporting needs an active-window ui test; the keyboard-only driver cannot exercise it.

### 7.3 What to cut for v1

VT snapshot (option b), per-tab opt-in, detached notifications, a session-management UI, a host
watchdog, configurable ring size, and multi-attach (one client per session in v1).

### 7.4 Honest user-visible limits

1. Scrollback after a relaunch is the last 1 MiB of output, not the full history.
2. Notifications that fire while Flaude is closed are not shown; the terminal is not running.
3. A program that ignores resize may look stale until it next prints.
4. Sessions survive Flaude quit and Flaude crash, but not logout, reboot or a host crash.
5. Every live tab costs about 2.2 MiB for its host plus its own shell and programs, even while
   detached.
6. Terminal modes are restored, the exact cursor position is not (the redraw usually hides it).
7. Only the owner instance sees and attaches sessions; guests cannot.
8. Pinned tabs never keep sessions.
9. The first keystrokes after a reattach can be lost; wait for the repaint before typing.
10. The tab directory comes from the session host, not from OSC 7, until Flaude wires the
    terminal's `pwd_changed` effect (a separate small fix).

### 7.5 Go / no-go

**Go** for option (a), opt-in, off by default in v1. The hard part is proven; the remaining work
is product wiring, lifecycle and tests.
