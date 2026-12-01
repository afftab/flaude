# Task 26 — IPC/quit robustness, config and Settings fixes (sweep 2)

Working tree order: items 1..9 as listed. Every fix has a regression test; each section
records the fail-before proof.

## Item 1 — R1 (MF-5): `Server::shutdown` could hang forever (quit freeze, lost final save)

**Verified**: real. `crates/flaude-proto/src/server.rs` woke the blocking `accept()` with a
connect to the socket path and then `join()`ed unconditionally. A probe test on this machine
confirmed macOS: `shutdown(2)` on a listening unix socket returns ENOTCONN and does NOT wake
`accept()`, so when the socket file was deleted the connect failed, the accept thread never
woke, and `shutdown` hung on the main thread inside `applicationWillTerminate`. The quit path
also ran `stop_ipc()` before `save_state_now()`, so the final session save was skipped.

**Fix**:
- The listener is now non-blocking; `accept_loop` blocks in `poll()` on the listening socket
  and a self-pipe (`UnixStream::pair`, created in `bind_with`) — event-driven, no busy loop.
  Accepted sockets get `set_nonblocking(false)` again (macOS inherits the listener's flag).
- `Server::shutdown` sets the stop flag, writes one byte to the self-pipe (and drops the
  write half, so POLLHUP is a fallback), then waits on a completion channel with a bounded
  `SHUTDOWN_JOIN` (1 s); on the impossible timeout it detaches instead of hanging quit.
  `Controller::shutdown` now saves the session FIRST, then stops IPC.

**Tests** (`flaude-proto/src/server.rs`): `shutdown_returns_when_the_socket_file_is_deleted`
(bind, delete the socket file, shutdown on a side thread must finish within 10 s and the file
must stay gone) and `shutdown_after_a_request_is_prompt_and_removes_the_socket` (served
request, bounded shutdown, socket removed, idempotent).
**Fail-before**: with the old code restored, `shutdown_returns_when_the_socket_file_is_deleted`
hung and FAILED after the 10 s guard ("shutdown hung after the socket file was deleted",
exit 101). With the fix: pass. The save/stop order swap has no unit test (needs a live
AppKit `Controller`); it is a pure order change verified by review.

## Item 2 — MF-4 (SR-7): Ghostty layer files and the control socket were never removed

**Verified**: real. Every launch wrote `defaults-<pid>.conf` / `override-<pid>.conf` into
`$TMPDIR/flaude-<uid>` (or `$FLAUDE_STATE_DIR/ghostty-layers`) and nothing ever deleted them
(no `remove_file` in the module or any shutdown path). The SIGTERM/SIGHUP path ended with
`std::process::exit(0)` and skipped the IPC teardown, so `flaude-<pid>.sock` also stayed
behind. The "instance bookkeeping" the reviewer mentions is a no-op: `instance.lock` is
kernel-managed flock (SPEC §3.17.4) and a normal quit intentionally never removes the file,
so the socket is the only thing the signal exit was missing.

**Fix**:
- `ghostty/config.rs`: new `remove_layer_files(dir, keep)` (injectable directory + pid
  predicate) classifies names via `layer_owner`: legacy `defaults.conf`/`override.conf`
  (always stale), per-pid layers and `.tmp` leftovers (stale when `keep(pid)` is false),
  anything else untouched. `prune_stale_layers()` (keep = own pid or `pid_alive`) runs at
  the top of `Config::load`, before this process writes its layers.
  `cleanup_own_layers()` (remove exactly this pid's files) runs in `Controller::shutdown`
  and in the new `Controller::prepare_signal_exit`.
- `signal_save.rs`: the signal handler now saves, then `prepare_signal_exit()` — which
  stops IPC (dropping `Ipc` runs `Server::shutdown`, unlinking the socket file) and removes
  the layer files — before `process::exit(0)`. With Item 1's bounded shutdown this is
  prompt even on a broken socket.

**Tests** (`ghostty::config`): `stale_layer_files_are_pruned_but_live_ones_are_kept`
(temp dir: dead-pid pair + dead-pid temp + legacy removed; own-pid, live-pid (pid 1 via the
real `pid_alive`) and a foreign `notes.conf` kept) and
`cleanup_own_layers_removes_this_processs_files` (real layer dir: own pair removed, a dead
pid's file left for the startup sweep).
**Fail-before**: with `layer_owner` treating legacy names as foreign the sweep test FAILED
(legacy survived); with `cleanup_own_layers` keeping `pid == own` inverted the cleanup test
FAILED (own files survived). Both pass with the fix.

## Item 3 — SC-2: a Settings write deleted the inline comment on the key it edited

**Verified**: real. `apply_edits_to_text` (`config_edit.rs`) built a fresh `toml_edit::Item`
and assigned it through `document[table][key] = item`, which replaces the whole item — and
the trailing `# comment` lives in the *value's* decor, so `compact = false # keep rows tall`
became `compact = true`, comment gone and spacing normalised (SPEC §3.14.6(e) wants comments
to survive every write; the old tests only compared untouched lines).

**Fix**: `keep_decor` copies the old value's decor (prefix = space after `=`, suffix =
trailing comment/whitespace) onto the new value whenever the key already holds a value, on
both the table path and the top-level path. An existing test changed semantics on purpose:
`untouched_lines_stay_byte_identical` now expects the cramped layout `compact=false` to be
preserved byte-for-byte (the value still flips), since decor is carried instead of reset.

**Tests** (`config_edit.rs`): `an_inline_comment_survives_the_edit`,
`every_value_type_keeps_its_inline_comment_and_spacing` (bool, string, int, float each with
`# note` and mixed spacing) and `comments_around_the_table_header_survive` (header comment
and table-level comment).
**Fail-before**: with the `keep_decor` call removed from the table path,
`an_inline_comment_survives_the_edit` FAILED (`compact = true` vs expected
`compact = true   # keep rows tall`); with the fix all 15 config_edit tests pass.
