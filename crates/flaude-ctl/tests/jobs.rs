//! End-to-end tests for the worker jobs (SPEC §3.19.10): real `flaude-ctl run-job`
//! wrappers under a temp jobs root, killed at the debug seam points, `spawn` against an
//! in-process fake app server, the running cap, and `wait`'s bounds. Nothing here touches
//! the user's HOME, config or Application Support: every process gets `FLAUDE_JOBS_DIR`
//! and `FLAUDE_CONFIG` pointed into temp dirs.

use flaude_ctl::jobs::lock::JobLock;
use flaude_ctl::jobs::root::ensure_root_at;
use flaude_ctl::jobs::run::TRUNCATED_MARKER;
use flaude_ctl::jobs::state::{JobState, Status};
use flaude_ctl::jobs::store::{self, JobPaths, NewJob};
use flaude_proto::protocol::TabInfo;
use flaude_proto::{Request, Responder, Server};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// The harness a chaos wrapper runs: the shell stays in the foreground of its own command
/// (a lone `sleep` would be exec-replaced, hiding the marker), and the marker makes the
/// orphan findable with `pgrep -f`. Every chaos test gets its own marker, so one test's
/// cleanup `pkill` cannot kill another test's orphan while it is being checked.
fn chaos_harness(marker: &str) -> String {
    // Two real commands (`#` must not swallow the `& wait`): the shell stays alive as the
    // process that carries the marker, because a lone `sleep 30` would be exec-replaced.
    format!("sleep 30 & wait #{marker}")
}

fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_flaude-ctl"));
    command.env_clear().stdin(Stdio::null());
    command
}

/// A temp jobs root plus a temp config whose `[workers]` table is `harnesses`. Both live
/// as long as the test.
struct TestEnv {
    jobs: tempfile::TempDir,
    config: tempfile::TempDir,
}

impl TestEnv {
    fn new(harnesses: &[(&str, &str)]) -> TestEnv {
        let jobs = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let mut text = String::from("[workers]\n");
        for (name, template) in harnesses {
            text.push_str(&format!("{name} = \"{template}\"\n"));
        }
        std::fs::write(config.path().join("config.toml"), text).unwrap();
        // tempfile's dir is 0755 on macOS; the jobs root is always owner-private.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(jobs.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        TestEnv { jobs, config }
    }

    fn root(&self) -> &Path {
        self.jobs.path()
    }

    fn config(&self) -> PathBuf {
        self.config.path().join("config.toml")
    }

    fn env(&self, command: &mut Command) {
        command
            .env("FLAUDE_JOBS_DIR", self.jobs.path())
            .env("FLAUDE_CONFIG", self.config())
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    }
}

/// Create one job through the library, the way `spawn` would.
fn new_job(env: &TestEnv, harness: &str, task: &str) -> (u64, JobPaths) {
    ensure_root_at(env.root()).unwrap();
    store::create_job(
        env.root(),
        NewJob {
            harness,
            cwd: "/tmp",
            parent_tab: None,
            task,
        },
    )
    .unwrap()
}

fn state_of(env: &TestEnv, id: u64) -> JobState {
    store::state_of(&JobPaths::new(env.root(), id), store::now_ms()).unwrap()
}

/// Start a real wrapper for job `id`; `stop_at` names a debug seam to pause at.
fn wrapper(env: &TestEnv, id: u64, stop_at: Option<&str>) -> Child {
    let mut command = bin();
    command.args(["run-job", &id.to_string()]);
    env.env(&mut command);
    if let Some(point) = stop_at {
        command.env("FLAUDE_JOBS_STOP_AT", point);
    }
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// The state the job ends in after a kill, within a bound (SPEC §3.19.10): the kernel
/// tears the dead wrapper's descriptors down asynchronously, so the lock can stay visible
/// for a moment.
fn state_becomes(env: &TestEnv, id: u64, expected: JobState, bound: Duration) -> JobState {
    let deadline = Instant::now() + bound;
    loop {
        let state = state_of(env, id);
        if state == expected {
            return state;
        }
        assert!(
            Instant::now() < deadline,
            "job {id} stayed {state:?}, wanted {expected:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Block until the wrapper shows it paused at `point` (SPEC §3.19.10 seam).
fn wait_for_point(folder: &Path, point: &str) {
    let marker = folder.join(format!(".stop-{point}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the wrapper never paused at {point}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill9(pid: u32) {
    // SAFETY: kill(2) sends SIGKILL to the wrapper this test spawned.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
}

/// Processes whose command line contains `marker` (the orphan harnesses).
fn pgrep(marker: &str) -> Vec<u32> {
    let output = Command::new("pgrep")
        .arg("-f")
        .arg(marker)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect()
}

fn pkill(marker: &str) {
    Command::new("pkill")
        .arg("-f")
        .arg(marker)
        .output()
        .unwrap();
}

/// A fake app: answers `tab.new` like the real one and records every request it saw.
fn start_server(path: &Path) -> (Server, Receiver<Request>) {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let (seen_tx, seen_rx) = mpsc::channel::<Request>();
    let server = Server::bind(path, tx).unwrap();
    std::thread::spawn(move || {
        for (req, responder) in rx {
            let _ = seen_tx.send(req.clone());
            match req {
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

/// A short socket path, like the app's own run dir constraint.
fn short_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("fc")
        .tempdir_in("/tmp")
        .unwrap()
}

/// Drain the test's wait on a child with a bound, then return its output.
fn bounded_output(child: Child, bound: Duration) -> (Option<i32>, String, String) {
    let mut child = child;
    let deadline = Instant::now() + bound;
    let mut code = None;
    while code.is_none() {
        assert!(
            Instant::now() < deadline,
            "the child did not finish within {bound:?}"
        );
        if let Some(status) = child.try_wait().unwrap() {
            code = status.code();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    (
        code,
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// ---------------------------------------------------------------- chaos cases (3.19.10)

#[test]
fn killed_before_the_lock_the_job_stays_pending() {
    let env = TestEnv::new(&[("chaos", &chaos_harness("t31beforelock"))]);
    let (id, paths) = new_job(&env, "chaos", "task text");
    let mut process = wrapper(&env, id, Some("before-lock"));
    wait_for_point(&paths.folder, "before-lock");
    assert_eq!(state_of(&env, id), JobState::Pending);
    kill9(process.id());
    // Still inside the 30 s grace: pending, no result, no status.
    state_becomes(&env, id, JobState::Pending, Duration::from_secs(5));
    assert!(!paths.result().exists());
    assert!(!paths.status().exists());
    process.wait().unwrap();
}

#[test]
fn killed_after_the_lock_the_job_is_lost_and_wait_returns() {
    let env = TestEnv::new(&[("chaos", &chaos_harness("t31afterlock"))]);
    let (id, paths) = new_job(&env, "chaos", "task text");
    // `wait` runs as a real process and must notice the kill without polling.
    let mut wait_command = bin();
    wait_command.args(["wait", &id.to_string(), "--timeout", "30"]);
    env.env(&mut wait_command);
    let wait_child = wait_command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut process = wrapper(&env, id, Some("after-lock"));
    wait_for_point(&paths.folder, "after-lock");
    assert_eq!(state_of(&env, id), JobState::Running);
    let killed = Instant::now();
    kill9(process.id());
    let (code, out, _err) = bounded_output(wait_child, Duration::from_secs(10));
    assert_eq!(code, Some(0));
    assert!(
        out.starts_with(&format!("{id} lost -1 ")),
        "unexpected wait output: {out:?}"
    );
    // Within the bound: `wait` returned well under a second after the kill.
    assert!(
        killed.elapsed() < Duration::from_secs(5),
        "wait took {:?} after the kill",
        killed.elapsed()
    );
    state_becomes(&env, id, JobState::Lost, Duration::from_secs(5));
    process.wait().unwrap();
}

#[test]
fn killed_before_the_status_rename_the_job_is_lost() {
    let env = TestEnv::new(&[("quick", "sh -c 'exit 3'")]);
    let (id, paths) = new_job(&env, "quick", "t");
    let mut process = wrapper(&env, id, Some("before-status"));
    wait_for_point(&paths.folder, "before-status");
    assert_eq!(state_of(&env, id), JobState::Running);
    kill9(process.id());
    state_becomes(&env, id, JobState::Lost, Duration::from_secs(5));
    assert!(!paths.status().exists());
    process.wait().unwrap();
}

#[test]
fn killed_after_the_status_rename_the_job_keeps_its_state() {
    let env = TestEnv::new(&[("quick", "sh -c 'exit 3'")]);
    let (id, paths) = new_job(&env, "quick", "t");
    let mut process = wrapper(&env, id, Some("after-status"));
    wait_for_point(&paths.folder, "after-status");
    // The rename already happened; the kill afterwards must not change the verdict.
    kill9(process.id());
    assert_eq!(
        state_becomes(&env, id, JobState::Failed(3), Duration::from_secs(5)),
        JobState::Failed(3)
    );
    assert_eq!(
        std::fs::read_to_string(paths.status()).unwrap(),
        "failed 3\n"
    );
    process.wait().unwrap();
}

// ------------------------------------------------------------------------ wait and run

#[test]
fn wait_reports_a_finished_job_with_its_result() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    let (id, paths) = new_job(&env, "echo", "hello job");
    let mut process = wrapper(&env, id, None);
    let mut wait_command = bin();
    wait_command.args(["wait", &id.to_string(), "--timeout", "30"]);
    env.env(&mut wait_command);
    let wait_child = wait_command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (code, out, _err) = bounded_output(wait_child, Duration::from_secs(30));
    assert_eq!(code, Some(0));
    let expected = format!(
        "{id} done 0 {}",
        std::fs::canonicalize(paths.result()).unwrap().display()
    );
    assert_eq!(out.trim(), expected);
    assert_eq!(
        std::fs::read_to_string(paths.result()).unwrap(),
        "hello job\n"
    );
    assert_eq!(state_of(&env, id), JobState::Done(0));
    let status = process.wait().unwrap();
    assert_eq!(status.code(), Some(0), "the wrapper exits with the harness");
}

#[test]
fn a_wrapper_exit_code_becomes_failed_status() {
    let env = TestEnv::new(&[("quick", "sh -c 'exit 3'")]);
    let (id, paths) = new_job(&env, "quick", "t");
    let mut process = wrapper(&env, id, None);
    let status = process.wait().unwrap();
    assert_eq!(status.code(), Some(3));
    assert_eq!(state_of(&env, id), JobState::Failed(3));
    assert_eq!(
        std::fs::read_to_string(paths.status()).unwrap(),
        "failed 3\n"
    );
}

#[test]
fn wait_prints_running_at_the_timeout_and_exits_zero() {
    let env = TestEnv::new(&[("chaos", &chaos_harness("t31timeout"))]);
    let (id, _) = new_job(&env, "chaos", "t");
    let mut wait_command = bin();
    wait_command.args(["wait", &id.to_string(), "--timeout", "1"]);
    env.env(&mut wait_command);
    let wait_child = wait_command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (code, out, _err) = bounded_output(wait_child, Duration::from_secs(10));
    assert_eq!(code, Some(0));
    assert_eq!(out, format!("{id} running\n"));
    // A pending job that outlives its grace prints running too, and stays that way until
    // the wrapper starts or the app deletes the folder.
    assert_eq!(state_of(&env, id), JobState::Pending);
}

#[test]
fn a_pending_job_turns_lost_when_its_grace_expires() {
    let env = TestEnv::new(&[("chaos", &chaos_harness("t31grace"))]);
    let (id, paths) = new_job(&env, "chaos", "t");
    // Age the meta so the grace ends 200 ms from now: `wait` must return on the computed
    // deadline - the turn to lost comes with no file event at all - not by polling.
    let mut meta = store::read_meta(&paths).unwrap();
    meta.start_ms = store::now_ms() - (30_000 - 200);
    std::fs::write(paths.meta(), serde_json::to_string(&meta).unwrap()).unwrap();
    let mut wait_command = bin();
    wait_command.args(["wait", &id.to_string(), "--timeout", "30"]);
    env.env(&mut wait_command);
    let started = Instant::now();
    let wait_child = wait_command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (code, out, _err) = bounded_output(wait_child, Duration::from_secs(15));
    assert_eq!(code, Some(0));
    assert!(out.starts_with(&format!("{id} lost -1 ")), "{out:?}");
    let waited = started.elapsed();
    assert!(
        waited <= Duration::from_secs(5),
        "the grace wake-up fired at {waited:?}"
    );
}

#[test]
fn a_big_result_is_capped_with_a_marker_line() {
    let env = TestEnv::new(&[("big", "yes | head -c 2000000")]);
    let (id, paths) = new_job(&env, "big", "t");
    let mut process = wrapper(&env, id, None);
    // The wrapper streams 2 MiB to its stdout: a terminal drains it, so must the test,
    // or the wrapper would block on a full pipe.
    let mut drain = process.stdout.take().unwrap();
    std::thread::spawn(move || {
        std::io::copy(&mut drain, &mut std::io::sink()).unwrap();
    });
    let status = process.wait().unwrap();
    assert_eq!(status.code(), Some(0));
    assert_eq!(state_of(&env, id), JobState::Done(0));
    let result = std::fs::read(paths.result()).unwrap();
    assert_eq!(result.len(), 1024 * 1024 + TRUNCATED_MARKER.len());
    let text = String::from_utf8_lossy(&result);
    assert!(
        text.trim_end().ends_with(&TRUNCATED_MARKER.trim()),
        "the file should end with the marker"
    );
}

// --------------------------------------------------------------------------- the cap

#[test]
fn the_cap_refuses_the_sixth_spawn() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    let mut guards = Vec::new();
    for i in 1..=5 {
        let (_, paths) = new_job(&env, "echo", &i.to_string());
        guards.push(JobLock::take(&paths.lock()).unwrap().unwrap());
    }
    let socket_dir = short_dir();
    let (_server, seen) = start_server(&socket_dir.path().join("s.sock"));
    let mut command = bin();
    command.args(["spawn", "echo", "sixth"]);
    env.env(&mut command);
    command.env("FLAUDE_SOCKET", socket_dir.path().join("s.sock"));
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("busy 5 running: 1 2 3 4 5"), "{err}");
    assert!(output.stdout.is_empty());
    // The refusal happens before any tab request.
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
}

// ----------------------------------------------------------------------------- spawn

#[test]
fn spawn_asks_the_app_for_a_nested_tab() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    let socket_dir = short_dir();
    let (_server, seen) = start_server(&socket_dir.path().join("s.sock"));
    let mut command = bin();
    command.args([
        "spawn",
        "echo",
        "hello job",
        "--cwd",
        &env.root().display().to_string(),
    ]);
    env.env(&mut command);
    command
        .env("FLAUDE_SOCKET", socket_dir.path().join("s.sock"))
        .env("FLAUDE_TAB_ID", "parent-9");
    let output = command.output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let folder = env.root().join("1");
    assert_eq!(out, format!("job 1 {}", folder.display()));
    assert_eq!(
        std::fs::read_to_string(folder.join("task.md")).unwrap(),
        "hello job"
    );
    let meta = store::read_meta(&JobPaths::new(env.root(), 1)).unwrap();
    assert_eq!(meta.version, 1);
    assert_eq!(meta.harness, "echo");
    assert_eq!(meta.cwd, env.root().display().to_string());
    assert_eq!(meta.parent_tab.as_deref(), Some("parent-9"));
    // The tab request carries the run command and the parent.
    let request = seen.recv_timeout(Duration::from_secs(1)).unwrap();
    let Request::TabNew(params) = request else {
        panic!("expected tab.new, got {request:?}");
    };
    assert_eq!(params.run.as_deref(), Some("flaude-ctl run-job 1"));
    assert_eq!(params.parent_tab_id.as_deref(), Some("parent-9"));
    // The tab shows the project directory the harness works in, not the job folder, and a
    // title that names the harness and the task (SPEC §3.19.12).
    assert_eq!(params.cwd.as_deref(), Some(meta.cwd.as_str()));
    assert_eq!(params.title.as_deref(), Some("echo: hello job"));
}

#[test]
fn spawn_reads_the_task_from_a_file() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    let socket_dir = short_dir();
    let (_server, seen) = start_server(&socket_dir.path().join("s.sock"));
    let task_file = env.root().join("task-input.md");
    std::fs::write(&task_file, "from a file\n").unwrap();
    let mut command = bin();
    command.args(["spawn", "echo", &format!("@{}", task_file.display())]);
    env.env(&mut command);
    command
        .env("FLAUDE_SOCKET", socket_dir.path().join("s.sock"))
        .env("FLAUDE_TAB_ID", "parent-9");
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        std::fs::read_to_string(env.root().join("1/task.md")).unwrap(),
        "from a file\n"
    );
    let _ = seen.recv_timeout(Duration::from_secs(1)).unwrap();
}

#[test]
fn spawn_without_the_app_deletes_the_folder() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    let mut command = bin();
    command.args(["spawn", "echo", "hello"]);
    env.env(&mut command);
    // A socket that answers nothing: the request fails without touching the run dir
    // fallback, so a real Flaude on this machine is never contacted.
    command.env("FLAUDE_SOCKET", env.root().join("absent.sock"));
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(
        err.contains("cannot open the worker tab for job 1"),
        "{err}"
    );
    // The folder is gone; only the spawn lock remains.
    let left: Vec<_> = std::fs::read_dir(env.root())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().parse::<u64>().is_ok())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn spawn_refuses_an_unknown_harness() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    let socket_dir = short_dir();
    let (_server, seen) = start_server(&socket_dir.path().join("s.sock"));
    let mut command = bin();
    command.args(["spawn", "nope", "hello"]);
    env.env(&mut command);
    command.env("FLAUDE_SOCKET", socket_dir.path().join("s.sock"));
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("unknown harness nope"), "{err}");
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
    assert!(!env.root().join("1").exists());
}

// ------------------------------------------------------------------------ jobs, kill

#[test]
fn jobs_lists_id_state_harness_and_age() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    new_job(&env, "echo", "a");
    let (_, running) = new_job(&env, "echo", "b");
    let _guard = JobLock::take(&running.lock()).unwrap().unwrap();
    let (_, done) = new_job(&env, "echo", "c");
    store::write_status(&done, Status::Done(0)).unwrap();
    let mut command = bin();
    command.arg("jobs");
    env.env(&mut command);
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let out = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out:?}");
    assert!(lines[0].starts_with("1 pending echo "), "{out:?}");
    assert!(lines[1].starts_with("2 running echo "), "{out:?}");
    assert!(lines[2].starts_with("3 done echo "), "{out:?}");
}

#[test]
fn kill_ends_a_running_job_and_its_harness() {
    let env = TestEnv::new(&[("chaos", &chaos_harness("t31kill"))]);
    let (id, paths) = new_job(&env, "chaos", "t");
    let mut process = wrapper(&env, id, Some("after-lock"));
    wait_for_point(&paths.folder, "after-lock");
    assert_eq!(state_of(&env, id), JobState::Running);
    let mut command = bin();
    command.args(["kill", &id.to_string()]);
    env.env(&mut command);
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.starts_with(&format!("killed {id} ")), "{out:?}");
    // The wrapper dies without a status: the job reads as lost, and the harness's process
    // group got the forwarded signal.
    let deadline = Instant::now() + Duration::from_secs(5);
    while state_of(&env, id) != JobState::Lost {
        assert!(Instant::now() < deadline, "the job never turned lost");
        std::thread::sleep(Duration::from_millis(20));
    }
    while !pgrep("t31kill").is_empty() {
        assert!(Instant::now() < deadline, "the harness survived the kill");
        std::thread::sleep(Duration::from_millis(20));
    }
    process.wait().unwrap();
    pkill("t31kill");
}

#[test]
fn kill_on_a_finished_job_has_nothing_to_do() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    let (_, done) = new_job(&env, "echo", "t");
    store::write_status(&done, Status::Done(0)).unwrap();
    let mut command = bin();
    command.args(["kill", "1"]);
    env.env(&mut command);
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("nothing to kill"), "{err}");
}

// ------------------------------------------------------------------ folder robustness

#[test]
fn a_read_only_root_gives_a_clear_error() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    ensure_root_at(env.root()).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(env.root(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let mut command = bin();
    command.args(["spawn", "echo", "hello"]);
    env.env(&mut command);
    let output = command.output().unwrap();
    std::fs::set_permissions(env.root(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("cannot use the jobs directory"), "{err}");
    assert!(err.contains("mode 555"), "{err}");
}

#[test]
fn a_missing_job_folder_is_reported_by_every_command() {
    let env = TestEnv::new(&[("echo", "echo {prompt}")]);
    for args in [["wait", "9"], ["kill", "9"], ["run-job", "9"]] {
        let mut command = bin();
        command.args(args);
        env.env(&mut command);
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("no such job 9"),
            "{args:?}"
        );
    }
}

// ---------------------------------------------------------------- live feed (3.19.13)

#[test]
fn a_streaming_harness_gets_a_feed_file_plain_terminal_lines_and_its_last_reply_as_the_result() {
    let script_dir = tempfile::tempdir().unwrap();
    let script = script_dir.path().join("fake-prime.sh");
    std::fs::write(
        &script,
        concat!(
            "echo '{\"type\":\"tool_execution_start\",\"toolName\":\"bash\",\"args\":{\"command\":\"ls\"}}'\n",
            "echo '{\"type\":\"tool_execution_end\",\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"a b\"}]},\"isError\":false}'\n",
            "echo '{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"all done\"}]}}'\n",
        ),
    )
    .unwrap();
    let template = format!("/bin/sh {} #prime-agent --mode json", script.display());
    let env = TestEnv::new(&[("fake", &template)]);
    let (id, paths) = new_job(&env, "fake", "task text");
    let output = wrapper(&env, id, None).wait_with_output().unwrap();
    let terminal = String::from_utf8_lossy(&output.stdout);
    assert!(terminal.contains("▸ bash  ls"), "{terminal}");
    assert!(terminal.contains("↳ a b"), "{terminal}");
    assert!(!terminal.contains("tool_execution_start"), "{terminal}");
    let events = std::fs::read_to_string(paths.events()).unwrap();
    assert_eq!(events.lines().count(), 3, "{events}");
    assert_eq!(
        std::fs::read_to_string(paths.result()).unwrap(),
        "all done\n"
    );
    assert_eq!(state_of(&env, id), JobState::Done(0));
}
