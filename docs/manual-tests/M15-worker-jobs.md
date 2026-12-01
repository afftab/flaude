# M15 — Worker jobs (owner checklist)

Everything here runs against your normal Flaude app and your real agent CLIs. The automated
side (chaos kills, caps, grace expiry, the sidebar states) is covered by
`crates/flaude-ctl/tests/{jobs.rs,orchestration.rs}` and the `worker-job-*.ui` driver scripts;
this checklist covers the parts only a human with real workers can see. Orchestration
instructions for the agents live in `docs/ORCHESTRATION.md`.

Setup: at least one real worker CLI installed and listed under `[workers]` in
`~/.config/flaude/config.toml` (e.g. `opencode = "opencode run {prompt}"`). Jobs live in
`~/Library/Application Support/Flaude/jobs/`.

## 1. A real worker end to end

1. From a terminal (inside a Flaude tab, so the worker nests), have your orchestrator run:
   ```sh
   flaude-ctl spawn opencode "In one sentence, say what this repository is."
   ```
2. Expect: one line `job <id> <folder>`; a new tab nested under the calling tab; the worker
   CLI running in it; the row shows the working ring while it runs.
3. `flaude-ctl wait <id>` blocks, then prints `<id> done 0 <result path>`.
4. `cat` the result path: it holds the worker's answer, and the terminal in the worker tab
   showed the same output live.
5. Repeat with your other workers (cursor-agent, claude, ...): same flow. A worker whose CLI
   exits non-zero prints `<id> failed <exit> <result path>` from `wait`.

## 2. Five at once, the sixth refused

1. Spawn five workers that take a while (any task that keeps them busy).
2. Expect: five nested worker tabs, all running; `flaude-ctl jobs` lists all five `running`.
3. Spawn a sixth: it is refused at once with
   `flaude-ctl: busy 5 running: <ids>`, exit code 1, no sixth tab, no job folder left behind.
4. `flaude-ctl wait <id>` on any of the five; as they finish, the sixth spawn works again.

## 3. Closing a worker tab

1. With a worker running, close its tab (⌘W).
2. Expect: the tab closes without a busy-confirmation prompt (the wrapper is a known
   short-lived job, its harness gets the hang-up/signal), and `flaude-ctl wait <id>` reports
   `<id> lost -1 <result path>`; the harness process is gone from `ps`.

## 4. A kill -9'd wrapper

1. Find the wrapper: `cat <folder>/pid`, then `kill -9 <pid>` from a terminal.
2. Expect: `flaude-ctl wait <id>` notices without polling and prints `<id> lost -1 <result
   path>` within a couple of seconds of the kill, even though the harness process group may
   still be alive (a dead wrapper is always detected: the lock dies with it).

## 5. Quit and relaunch with a stale job

1. Spawn a worker, then quit Flaude while it runs (⌘Q).
2. With Flaude gone, try `flaude-ctl spawn opencode "hi"` in a plain terminal: an error and
   exit 1, no worker tab, and no orphan folder left in the jobs directory.
3. Make a stale pending job by hand: create `~/Library/Application Support/Flaude/jobs/99/`
   with a `task.md`, a `meta.json` (`version`, `harness`, `cwd`, `start_ms` several minutes
   old) and an empty `lock`, no `status`.
4. Relaunch Flaude.
5. Expect: the running job's tab is not restored (jobs are runtime-only); `flaude-ctl jobs`
   shows the killed-with-the-app job as `lost`; the hand-made pending job reads `lost`
   after its 30 s grace; the sidebar never invents a worker row for a folder whose tab is
   not there.
6. Finished jobs older than 7 days are deleted at launch: drop an old finished folder in
   (with `status`), relaunch, it is gone.

## 6. Privacy spot-check

1. `ls -la ~/Library/Application Support/Flaude/jobs/`: the folder is `drwx------` (0700) and
   each job folder 0700 with `task.md`/`result.md`/`status` 0600.
2. The task and result text appear nowhere in Flaude's UI beyond the tab's own terminal: no
   notification body, no log line, no `state.json` entry carries them.
