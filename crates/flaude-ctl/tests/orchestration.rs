//! The orchestrator loop end to end (SPEC §3.19.9): the real `flaude-ctl` binary doing
//! exactly what `docs/ORCHESTRATION.md` tells an orchestrator — `spawn`, the tab's
//! `run-job` command taken from the tab request (what the worker tab types), `wait`,
//! `result.md`, `jobs`, and `kill` on a running job — against an in-process fake app
//! server. Nothing touches the user's HOME, config or Application Support: every process
//! gets `FLAUDE_JOBS_DIR`, `FLAUDE_CONFIG` and `FLAUDE_SOCKET` pointed into temp dirs.

use flaude_proto::protocol::TabInfo;
use flaude_proto::{Request, Responder, Server};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// The `flaude-ctl` binary under test, with a clean environment.
fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_flaude-ctl"));
    command.env_clear().stdin(Stdio::null());
    command
}

/// A socket path short enough for a unix socket, like the app's own run dir.
fn short_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("fc")
        .tempdir_in("/tmp")
        .unwrap()
}

/// A fake app that answers `tab.new` like the real one and records every request, so the
/// test can take the tab's `run-job` command from the request, the way the worker tab does.
fn start_server(path: &Path) -> (Server, Receiver<Request>) {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let (seen_tx, seen_rx) = mpsc::channel::<Request>();
    let server = Server::bind(path, tx).unwrap();
    std::thread::spawn(move || {
        for (request, responder) in rx {
            let _ = seen_tx.send(request.clone());
            match request {
                Request::Ping => responder.ok_empty(),
                Request::TabNew(_) => responder.ok_value(&TabInfo {
                    id: "NEW".into(),
                    title: "".into(),
                    cwd: "/".into(),
                    status: "idle".into(),
                    active: false,
                    agent_kind: None,
                    parent_id: None,
                    pinned: false,
                    color: None,
                }),
                _ => responder.ok_empty(),
            }
        }
    });
    (server, seen_rx)
}

/// Temp jobs root (0700) and temp config, alive as long as the test.
struct TestEnv {
    jobs: tempfile::TempDir,
    config: tempfile::TempDir,
}

impl TestEnv {
    /// Three harnesses cover the loop: one that fails after output, one that succeeds,
    /// one that sleeps long enough to be killed.
    fn new() -> TestEnv {
        let jobs = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let table = "[workers]\n\
                     flaky = \"sh -c 'echo hello; exit 3'\"\n\
                     quick = \"echo done-fast\"\n\
                     nap = \"sleep 30\"\n";
        std::fs::write(config.path().join("config.toml"), table).unwrap();
        // tempfile's dir is 0755 on macOS; the jobs root is always owner-private.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(jobs.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        TestEnv { jobs, config }
    }

    fn root(&self) -> &Path {
        self.jobs.path()
    }

    fn env(&self, command: &mut Command) {
        command
            .env("FLAUDE_JOBS_DIR", self.jobs.path())
            .env("FLAUDE_CONFIG", self.config.path().join("config.toml"))
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    }
}

/// `spawn <harness> <task>`; returns the one printed line.
fn spawn(env: &TestEnv, socket: &Path, harness: &str, task: &str) -> String {
    let mut command = bin();
    command.args(["spawn", harness, task]);
    env.env(&mut command);
    command
        .env("FLAUDE_SOCKET", socket)
        .env("FLAUDE_TAB_ID", "orch-1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "spawn failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// `job <id> <folder>`, the line `spawn` prints.
fn parse_job_line(line: &str) -> (u64, PathBuf) {
    let rest = line
        .strip_prefix("job ")
        .unwrap_or_else(|| panic!("unexpected spawn output {line:?}"));
    let (id, folder) = rest
        .split_once(' ')
        .unwrap_or_else(|| panic!("no folder in {line:?}"));
    (id.parse().unwrap(), PathBuf::from(folder))
}

/// The `run` command the fake app received for the last spawn: what the worker tab types.
fn tab_run_command(seen: &Receiver<Request>) -> String {
    let Request::TabNew(params) = seen.recv_timeout(Duration::from_secs(1)).unwrap() else {
        panic!("the spawn did not ask the app for a tab");
    };
    params.run.expect("the tab request carried no run command")
}

/// `flaude-ctl run-job <id>` from the tab request's run text (`flaude-ctl` itself is the
/// binary under test, its arguments are what follows).
fn tab_command(env: &TestEnv, run: &str) -> Command {
    let words: Vec<&str> = run.split_whitespace().collect();
    assert_eq!(
        words.first(),
        Some(&"flaude-ctl"),
        "unexpected tab run {run:?}"
    );
    assert_eq!(words.get(1), Some(&"run-job"), "unexpected tab run {run:?}");
    let mut command = bin();
    command.args(&words[1..]);
    env.env(&mut command);
    command
}

/// Run the tab's command and collect it to the end.
fn run_tab_command(env: &TestEnv, run: &str) -> Output {
    let mut command = tab_command(env, run);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command.spawn().unwrap().wait_with_output().unwrap()
}

/// Start the tab's command and leave it running (the worker the test has not waited on).
fn start_tab_command(env: &TestEnv, run: &str) -> Child {
    let mut command = tab_command(env, run);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command.spawn().unwrap()
}

/// `wait` on the ids; its stdout lines.
fn wait_lines(env: &TestEnv, ids: &[u64]) -> Vec<String> {
    let mut command = bin();
    command.arg("wait");
    for id in ids {
        command.arg(id.to_string());
    }
    command.arg("--timeout").arg("30");
    env.env(&mut command);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "wait failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

/// `jobs`; one line per job, `id state harness age`.
fn job_rows(env: &TestEnv) -> Vec<String> {
    let mut command = bin();
    command.arg("jobs");
    env.env(&mut command);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "jobs failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

/// `kill <id>`; the printed line.
fn kill_line(env: &TestEnv, id: u64) -> String {
    let mut command = bin();
    command.args(["kill", &id.to_string()]);
    env.env(&mut command);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "kill failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Block until `jobs` shows the id running (the wrapper holds the lock and wrote its pid).
fn wait_until_running(env: &TestEnv, id: u64) {
    let prefix = format!("{id} running ");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if job_rows(env).iter().any(|row| row.starts_with(&prefix)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "job {id} never showed as running"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The line `wait` prints for a finished or lost job: `<id> <verdict> <result path>`,
/// with the result path canonicalized the way `wait` shows it (`/tmp` resolved).
fn finished_line(id: u64, verdict: &str, result: &Path) -> String {
    format!(
        "{id} {verdict} {}",
        std::fs::canonicalize(result).unwrap().display()
    )
}

/// The whole loop the orchestrator instructions name, on real processes (SPEC §3.19.9):
/// one phase per harness, in the order an orchestrator meets them.
#[test]
fn the_orchestrator_loop_spawn_run_wait_jobs_kill() {
    let env = TestEnv::new();
    let socket_dir = short_dir();
    let socket = socket_dir.path().join("s.sock");
    let (_server, seen) = start_server(&socket);
    spawn_run_wait_fail(&env, &socket, &seen);
    spawn_run_wait_done(&env, &socket, &seen);
    spawn_kill_wait_lost(&env, &socket, &seen);
}

/// `spawn`, the tab's `run-job` by hand, `wait` reporting `failed 3`, `result.md` holding
/// the worker's stdout, `jobs` listing the finished job.
fn spawn_run_wait_fail(env: &TestEnv, socket: &Path, seen: &Receiver<Request>) {
    let line = spawn(env, socket, "flaky", "say hello");
    let (id, folder) = parse_job_line(&line);
    assert_eq!(id, 1);
    assert_eq!(folder, env.root().join("1"));
    assert_eq!(
        std::fs::read_to_string(folder.join("task.md")).unwrap(),
        "say hello"
    );
    let run = tab_run_command(seen);
    assert_eq!(run, "flaude-ctl run-job 1");
    let output = run_tab_command(env, &run);
    assert_eq!(output.status.code(), Some(3));
    let expected = finished_line(id, "failed 3", &env.root().join("1/result.md"));
    assert_eq!(wait_lines(env, &[id]), vec![expected]);
    assert_eq!(
        std::fs::read_to_string(env.root().join("1/result.md")).unwrap(),
        "hello\n"
    );
    let rows = job_rows(env);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("1 failed flaky "), "{rows:?}");
}

/// The same loop for a succeeding harness: `wait` reports `done 0`.
fn spawn_run_wait_done(env: &TestEnv, socket: &Path, seen: &Receiver<Request>) {
    let line = spawn(env, socket, "quick", "be quick");
    let (done_id, _) = parse_job_line(&line);
    assert_eq!(done_id, 2);
    let run = tab_run_command(seen);
    let output = run_tab_command(env, &run);
    assert_eq!(output.status.code(), Some(0));
    let expected = finished_line(done_id, "done 0", &env.root().join("2/result.md"));
    assert_eq!(wait_lines(env, &[done_id]), vec![expected]);
}

/// `kill` ends a running sleep job, and `wait` reports it lost (no exit code exists).
fn spawn_kill_wait_lost(env: &TestEnv, socket: &Path, seen: &Receiver<Request>) {
    let line = spawn(env, socket, "nap", "take your time");
    let (nap_id, _) = parse_job_line(&line);
    assert_eq!(nap_id, 3);
    let run = tab_run_command(seen);
    let mut wrapper = start_tab_command(env, &run);
    wait_until_running(env, nap_id);
    let killed = kill_line(env, nap_id);
    assert!(
        killed.starts_with(&format!("killed {nap_id} ")),
        "{killed:?}"
    );
    let expected = finished_line(nap_id, "lost -1", &env.root().join("3/result.md"));
    assert_eq!(wait_lines(env, &[nap_id]), vec![expected]);
    let status = wrapper.wait().unwrap();
    assert_eq!(status.code(), Some(143)); // 128 + SIGTERM
}
