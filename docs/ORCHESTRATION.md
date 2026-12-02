# Delegating to worker agents (docs for orchestrators)

**Claude Code needs nothing from you.** While *Install agent hooks* is on (Settings, or
`general.install_hooks`), Flaude keeps this block in `~/.claude/CLAUDE.md` between
`<!-- flaude:orchestration:begin -->` and `<!-- flaude:orchestration:end -->` (edit outside
the markers freely; delete the block and turn the switch off to stop it) and, on the first
launch that finds `claude`, `codex`, `opencode`, `gemini` or `prime-agent` on your `PATH`,
adds a `[workers]` line for each. It does this once, so lines you edit or delete stay that
way. The seeded commands let a worker edit files in its directory but never skip a
permission check.

For any other orchestrator, paste the block below into its instruction file (`AGENTS.md`,
Cursor rules, ...). Everything after it is for the human setting this up.

---

## Instructions for the orchestrator (paste this)

Hand a task to a worker agent; it runs in its own terminal tab:

```sh
flaude-ctl spawn opencode "Fix the failing test in crates/api; run cargo test"
```

That prints `job <id> <folder>` and opens a worker tab in Flaude.

- `flaude-ctl wait <id>` blocks and prints `<id> done|failed|lost <exit> <result path>`;
  at the timeout (90 s default) it prints `<id> running` and exits 0 - call `wait` again.
  Start it as a background command right after `spawn` (Claude Code: Bash with
  `run_in_background`): it returns the instant the job ends, so the orchestrator is woken
  without sleeping or polling.
  With several ids it returns for the first that finishes.
- Read the worker's answer only when needed: the file at the printed result path.
- `flaude-ctl jobs` lists jobs and states; `flaude-ctl kill <id>` ends a running job.
- `busy <n> running: <ids>` from `spawn` means the limit is full: call `wait`, then
  `spawn` again.

---

## For the human: setup

### The `[workers]` table

`spawn` accepts only harness names from the `[workers]` table of Flaude's config
(`~/.config/flaude/config.toml`). The orchestrator can never supply a command, only a task
and a name. One line per tool:

```toml
[workers]
opencode = "opencode run {prompt}"
# cursor-agent = "cursor-agent <headless flags> {prompt}"
# claude = "claude <headless flags> {prompt}"
# command-code = "command-code <headless flags> {prompt}"
```

Each template runs under `/bin/sh -c` in the job's working directory. `{prompt}` stands for
`"$FLAUDE_TASK"`, an environment variable carrying the task text, so the text is never parsed
by the shell. A task is at most 64 KiB. The examples show each CLI's headless mode (run one
prompt, exit); headless flags differ between versions and tools - check `--help` of your
installed tool before uncommenting a line. A new tool is one line of config; nothing in
Flaude knows a tool's name.

At most `jobs.max_running` jobs (default 5, `[jobs]` in the same config) run at once.

### Let the orchestrator run the commands

If your orchestrator asks for approval before every shell command, add `flaude-ctl *` to its
command allowlist so `spawn`, `wait`, `jobs` and `kill` run without a prompt each time.
That is the full set a worker orchestration needs; the commands touch only the jobs folder
below and Flaude's control socket.

### Where jobs live

`~/Library/Application Support/Flaude/jobs/<id>/`, private to your user (mode 0700; symlinks
are never followed). One folder per job: `task.md` (the prompt), `result.md` (the worker's
output, capped at 1 MiB with a marker line when cut), `status` (`done <exit>` or
`failed <exit>`), `meta.json` (harness, working directory, start time), `lock`, and `pid`
(the wrapper process, used by `kill`). Flaude itself reads only `status`, `meta.json` and
whether the lock exists - never the prompt or the answer - and nothing from the folder goes
into its logs, notifications or the control socket's events. Finished jobs older than 7 days
are deleted at the next launch.

Manual test procedure: `docs/manual-tests/milestones.md`.
