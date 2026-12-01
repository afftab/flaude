//! End-to-end tests for the `flaude-ctl` binary against an in-process server.

use flaude_proto::protocol::{SessionInfoParams, TabInfo, TabNewParams};
use flaude_proto::{AgentEvent, Request, Responder, Server, TabListResult};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_flaude-ctl"));
    c.env_clear().stdin(Stdio::null());
    c
}

fn short_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("fc")
        .tempdir_in("/tmp")
        .unwrap()
}

fn start_server(path: &Path) -> (Server, Receiver<AgentEvent>) {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let (ev_tx, ev_rx) = mpsc::channel();
    let server = Server::bind(path, tx).unwrap();
    std::thread::spawn(move || {
        for (req, resp) in rx {
            match req {
                Request::AgentEvent(e) => {
                    let _ = ev_tx.send(*e);
                    resp.ok_empty();
                }
                Request::Ping => resp.ok_empty(),
                Request::TabList => resp.ok_value(&TabListResult {
                    tabs: vec![TabInfo {
                        id: "T1".into(),
                        title: "one".into(),
                        cwd: "/x".into(),
                        status: "idle".into(),
                        active: true,
                        agent_kind: None,
                        parent_id: None,
                        pinned: true,
                        color: Some(1),
                    }],
                }),
                Request::TabNew(_) => resp.ok_value(&TabInfo {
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
                Request::TabFocus(_) => resp.error("not_found", "no such tab"),
                Request::TabRename(_) => resp.ok_empty(),
                Request::TabPin(_) => resp.ok_empty(),
                Request::TabUnpin(_) => resp.ok_empty(),
                Request::SessionInfo(_) => resp.ok_empty(),
            }
        }
    });
    (server, ev_rx)
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Run `cmd` with `input` on its stdin and collect everything.
fn run_with_stdin(cmd: &mut Command, input: &[u8]) -> Output {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    child.wait_with_output().unwrap()
}

#[test]
fn hook_without_env_is_silent_exit_0() {
    let o = bin().args(["hook", "claude", "Stop"]).output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
    // only one of the two vars
    let o = bin()
        .env("FLAUDE_SOCKET", "/nonexistent")
        .args(["hook", "claude", "Stop"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
}

/// A config that still carries our Codex entry (installer removed, SPEC §1.2.7) must keep
/// working: exit 0 at once, nothing read, nothing sent.
#[test]
fn hook_codex_is_a_fail_safe_no_op() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_server(&p);
    let started = std::time::Instant::now();
    let o = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "tab-1")
        .args(["hook", "codex", "Stop"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
    // far below the 300 ms budget, and no event reached the socket
    assert!(started.elapsed() < std::time::Duration::from_millis(200));
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn hook_delivers_event() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_server(&p);
    let mut child = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "tab-1")
        .args(["hook", "claude", "PreToolUse"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(br#"{"session_id":"sess-9","tool_name":"Bash"}"#)
            .unwrap();
    }
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
    let e = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(e.tab_id, "tab-1");
    assert_eq!(
        (e.agent.as_str(), e.event.as_str()),
        ("claude", "PreToolUse")
    );
    assert_eq!(e.session_id.as_deref(), Some("sess-9"));
    // The typed field arrives; the raw payload is never sent (SPEC §3.8.5).
    assert_eq!(e.tool_name.as_deref(), Some("Bash"));
    assert_eq!(e.payload, serde_json::Value::Null);
}

#[test]
fn hook_forwards_subagent_fields() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_server(&p);
    // A loaded machine can make the 300 ms default expire before the event is written;
    // this test checks the fields, not the budget, so it raises it (production stays 300 ms).
    let mut child = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "tab-1")
        .env("FLAUDE_HOOK_BUDGET_MS", "5000")
        .args(["hook", "claude", "SubagentStart"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(br#"{"session_id":"abc","hook_event_name":"SubagentStart","agent_id":"agent-abc123","agent_type":"Explore","transcript_path":"/Users/x/y.jsonl"}"#)
            .unwrap();
    }
    assert!(child.wait_with_output().unwrap().status.success());
    let e = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(e.event, "SubagentStart");
    assert_eq!(e.agent_id.as_deref(), Some("agent-abc123"));
    assert_eq!(e.agent_type.as_deref(), Some("Explore"));
    // only typed fields travel; the transcript path never reaches the app
    assert_eq!(e.payload, serde_json::Value::Null);
}

#[test]
fn hook_tolerates_invalid_and_empty_stdin() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_server(&p);
    for _ in 0..2 {
        let o = bin()
            .env("FLAUDE_SOCKET", &p)
            .env("FLAUDE_TAB_ID", "t")
            .args(["hook", "claude", "Stop"])
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(0));
        let e = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(e.session_id, None);
        assert_eq!(e.tool_name, None);
        assert_eq!(e.payload, serde_json::Value::Null);
    }
}

#[test]
fn hook_dead_socket_exits_0_quietly_unless_debug() {
    let d = short_dir();
    let p = d.path().join("none.sock");
    let o = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "t")
        .args(["hook", "claude", "Stop"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
    let o = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "t")
        .env("FLAUDE_DEBUG", "1")
        .args(["hook", "claude", "Stop"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty());
    assert!(!o.stderr.is_empty());
}

#[test]
fn hook_respects_time_budget_with_stuck_server_and_stdin() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let _server = Server::bind(&p, tx).unwrap();
    let held = std::thread::spawn(move || rx.recv_timeout(Duration::from_secs(3)).ok()); // never answers
    let mut child = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "t")
        .args(["hook", "claude", "Stop"])
        .stdin(Stdio::piped()) // never closed, never written
        .spawn()
        .unwrap();
    let t = Instant::now();
    let st = child.wait().unwrap();
    assert_eq!(st.code(), Some(0));
    assert!(
        t.elapsed() < Duration::from_millis(900),
        "{:?}",
        t.elapsed()
    );
    let _ = held.join();
}

/// The stuck-server case proper: the payload arrives at once and stdin closes, so the hook
/// really connects and waits for an answer that never comes. The request must reach the
/// server (proving the deadline under test is the answer wait, not the stdin wait) and the
/// hook must still exit 0 inside its budget.
#[test]
fn hook_gives_up_on_a_server_that_received_the_request_and_never_answers() {
    use std::io::Write;
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let _server = Server::bind(&p, tx).unwrap();
    // Keep the responder alive (unanswered) until after the hook is gone: dropping it would
    // answer `internal` and end the wait early.
    let held = std::thread::spawn(move || rx.recv_timeout(Duration::from_secs(3)).ok());
    let mut child = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "t")
        .args(["hook", "claude", "Stop"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(br#"{"session_id":"abc","hook_event_name":"Stop"}"#)
        .unwrap();
    drop(stdin);
    let t = Instant::now();
    let st = child.wait().unwrap();
    let elapsed = t.elapsed();
    assert_eq!(st.code(), Some(0));
    assert!(
        elapsed < Duration::from_millis(900),
        "the hook waited {elapsed:?} for a server that never answers"
    );
    let received = held.join().unwrap();
    assert!(
        received.is_some(),
        "the request never reached the server, so the answer deadline was not exercised"
    );
}

/// `doctor` names every broken link and exits non-zero: outside a tab the three tab variables
/// are missing, and a settings file without hooks is reported with the installer command.
#[test]
fn doctor_reports_a_missing_environment_and_missing_hooks() {
    let d = short_dir();
    let settings = d.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let o = bin()
        .env_clear()
        .env("HOME", d.path())
        .env("FLAUDE_RUN_DIR", d.path())
        .args(["doctor", "--settings"])
        .arg(&settings)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("FLAUDE_TAB_ID is not set"), "{out}");
    assert!(out.contains("FLAUDE_CTL is not set"), "{out}");
    assert!(out.contains("missing hooks"), "{out}");
    assert!(out.contains("install-hooks claude"), "{out}");
}

#[test]
fn hook_budget_env_extends_the_deadline() {
    // A server that answers after 500 ms: within the raised budget, outside the 300 ms
    // default. Success is observable only through the absence of the debug error, because
    // the hook always exits 0.
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let _server = Server::bind(&p, tx).unwrap();
    std::thread::spawn(move || {
        if let Ok((req, resp)) = rx.recv() {
            std::thread::sleep(Duration::from_millis(500));
            match req {
                Request::AgentEvent(_) => resp.ok_empty(),
                _ => resp.ok_empty(),
            }
        }
    });
    let o = bin()
        .env("FLAUDE_SOCKET", &p)
        .env("FLAUDE_TAB_ID", "t")
        .env("FLAUDE_HOOK_BUDGET_MS", "2000")
        .env("FLAUDE_DEBUG", "1")
        .args(["hook", "claude", "Stop"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(
        o.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn tab_commands_and_ping() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, _rx) = start_server(&p);
    let run = |args: &[&str]| bin().arg("--socket").arg(&p).args(args).output().unwrap();
    let o = run(&["ping"]);
    assert!(o.status.success());
    assert_eq!(out(&o), "pong\n");
    let o = run(&["tab", "list", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&out(&o)).unwrap();
    assert_eq!(v[0]["id"], "T1");
    let o = run(&["tab", "list"]);
    let list = out(&o);
    assert!(list.contains("T1") && list.starts_with('*'));
    // the pin marker is the second column (SPEC §3.17.3)
    assert!(list.starts_with("*P "), "{list}");
    assert_eq!(list, "*P T1\tidle\tone\t/x\n");
    assert_eq!(
        out(&run(&["tab", "new", "--cwd", "/tmp", "--title", "x"])),
        "NEW\n"
    );
    assert!(run(&["tab", "rename", "T1", "name"]).status.success());
    let o = run(&["tab", "focus", "missing"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("no such tab"));
}

/// A server that records every `tab.pin` / `tab.unpin` it receives.
fn start_pin_server(path: &Path) -> (Server, Receiver<(bool, String)>) {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let (pin_tx, pin_rx) = mpsc::channel();
    let server = Server::bind(path, tx).unwrap();
    std::thread::spawn(move || {
        for (req, resp) in rx {
            match req {
                Request::TabPin(params) => {
                    let _ = pin_tx.send((true, params.tab_id));
                    resp.ok_empty();
                }
                Request::TabUnpin(params) => {
                    let _ = pin_tx.send((false, params.tab_id));
                    resp.ok_empty();
                }
                _ => resp.ok_empty(),
            }
        }
    });
    (server, pin_rx)
}

#[test]
fn tab_pin_and_unpin_take_an_id_or_the_environment() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_pin_server(&p);
    let run = |args: &[&str]| {
        bin()
            .env("FLAUDE_SOCKET", &p)
            .env("FLAUDE_TAB_ID", "tab-1")
            .args(args)
            .output()
            .unwrap()
    };
    // an explicit id
    let o = run(&["tab", "pin", "tab-9"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        (true, "tab-9".into())
    );
    // the id defaults to $FLAUDE_TAB_ID
    let o = run(&["tab", "unpin"]);
    assert!(o.status.success());
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        (false, "tab-1".into())
    );
    // without either, the command refuses instead of guessing
    let o = bin()
        .env("FLAUDE_SOCKET", &p)
        .args(["tab", "pin"])
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("FLAUDE_TAB_ID"));
}

/// A server that records every `tab.new` it receives.
fn start_tab_new_server(path: &Path) -> (Server, Receiver<TabNewParams>) {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let (params_tx, params_rx) = mpsc::channel();
    let server = Server::bind(path, tx).unwrap();
    std::thread::spawn(move || {
        for (req, resp) in rx {
            if let Request::TabNew(params) = req {
                let _ = params_tx.send(params);
                resp.ok_value(&TabInfo {
                    id: "NEW".into(),
                    title: "".into(),
                    cwd: "/".into(),
                    status: "idle".into(),
                    active: false,
                    agent_kind: None,
                    parent_id: None,
                    pinned: false,
                    color: None,
                });
            } else {
                resp.ok_empty();
            }
        }
    });
    (server, params_rx)
}

#[test]
fn tab_new_sends_the_parent_from_the_environment() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_tab_new_server(&p);
    let run = |args: &[&str]| {
        bin()
            .env("FLAUDE_SOCKET", &p)
            .env("FLAUDE_TAB_ID", "tab-1")
            .args(args)
            .output()
            .unwrap()
    };
    // the parent defaults to $FLAUDE_TAB_ID, and --run travels with it
    let o = run(&["tab", "new", "--title", "t", "--run", "echo hi"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        out(&o),
        "NEW
"
    );
    let params = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(params.parent_tab_id.as_deref(), Some("tab-1"));
    assert_eq!(params.run.as_deref(), Some("echo hi"));
    assert_eq!(params.title.as_deref(), Some("t"));
    // --parent overrides the environment
    let o = run(&["tab", "new", "--parent", "tab-9"]);
    assert!(o.status.success());
    let params = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(params.parent_tab_id.as_deref(), Some("tab-9"));
    // --no-parent wins over the environment
    let o = run(&["tab", "new", "--no-parent"]);
    assert!(o.status.success());
    let params = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(params.parent_tab_id, None);
    assert_eq!(params.run, None);
}

#[test]
fn tab_new_without_flaude_tab_id_creates_a_top_level_tab() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_tab_new_server(&p);
    let o = bin()
        .env("FLAUDE_SOCKET", &p)
        .args(["tab", "new"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let params = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(params.parent_tab_id, None);
}

#[test]
fn tab_new_refuses_a_bad_run_before_contacting_the_app() {
    // No server at this path: a connection error would prove the app was contacted.
    let missing = "/nonexistent/flaude-test.sock";
    let too_long = "x".repeat(5 * 1024);
    let o = bin()
        .arg("--socket")
        .arg(missing)
        .args(["tab", "new", "--run", &too_long])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.contains("limit"), "{stderr}");
    assert!(!stderr.contains("cannot connect"), "{stderr}");
    // a control character (here a newline) is refused the same way
    let o = bin()
        .arg("--socket")
        .arg(missing)
        .args([
            "tab",
            "new",
            "--run",
            "echo hi
rm -rf /",
        ])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.contains("control character"), "{stderr}");
    assert!(!stderr.contains("cannot connect"), "{stderr}");
}

#[test]
fn tab_new_parent_and_no_parent_conflict() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, _rx) = start_tab_new_server(&p);
    let o = bin()
        .arg("--socket")
        .arg(&p)
        .args(["tab", "new", "--parent", "a", "--no-parent"])
        .output()
        .unwrap();
    assert!(!o.status.success());
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

/// A server that records every request it receives and answers `ok` to all of them.
fn start_recording_server(path: &Path) -> (Server, Receiver<Request>) {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let (seen_tx, seen_rx) = mpsc::channel();
    let server = Server::bind(path, tx).unwrap();
    std::thread::spawn(move || {
        for (req, resp) in rx {
            let _ = seen_tx.send(req);
            resp.ok_empty();
        }
    });
    (server, seen_rx)
}

/// Run `flaude-ctl` with `dir` as the caller's working directory, talking to `socket`.
fn run_in_dir(dir: &Path, socket: &Path, args: &[&str]) -> Output {
    bin()
        .env("FLAUDE_SOCKET", socket)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn next_request(rx: &Receiver<Request>) -> Request {
    rx.recv_timeout(Duration::from_secs(1)).unwrap()
}

#[test]
fn tab_new_resolves_a_relative_cwd_against_the_callers_directory() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_recording_server(&p);
    // The app resolves a relative path against its own cwd (`/` after a Dock launch): the
    // CLI sends the caller's path instead.
    let o = run_in_dir(d.path(), &p, &["tab", "new", "--cwd", "sub"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let Request::TabNew(params) = next_request(&rx) else {
        panic!("expected a tab.new");
    };
    let here = std::fs::canonicalize(d.path()).unwrap();
    assert_eq!(params.cwd.as_deref(), here.join("sub").to_str());
    // an absolute path is sent as is
    let o = run_in_dir(d.path(), &p, &["tab", "new", "--cwd", "/tmp"]);
    assert!(o.status.success());
    let Request::TabNew(params) = next_request(&rx) else {
        panic!("expected a tab.new");
    };
    assert_eq!(params.cwd.as_deref(), Some("/tmp"));
    // no --cwd still means "inherit"
    let o = run_in_dir(d.path(), &p, &["tab", "new"]);
    assert!(o.status.success());
    let Request::TabNew(params) = next_request(&rx) else {
        panic!("expected a tab.new");
    };
    assert_eq!(params.cwd, None);
}

#[test]
fn tab_titles_are_cleaned_before_they_are_sent() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, rx) = start_recording_server(&p);
    // (a NUL byte cannot travel in argv; the escape character can)
    let long = format!("Refactor\n auth{}\u{1b}", "x".repeat(300));
    let o = run_in_dir(d.path(), &p, &["tab", "new", "--title", &long]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let Request::TabNew(params) = next_request(&rx) else {
        panic!("expected a tab.new");
    };
    let title = params.title.unwrap();
    assert_eq!(title.chars().count(), 256);
    assert!(title.starts_with("Refactor auth"), "{title:?}");
    assert!(!title.chars().any(char::is_control), "{title:?}");
    // the rename argument is cleaned the same way
    let o = run_in_dir(d.path(), &p, &["tab", "rename", "T1", "a\nb"]);
    assert!(o.status.success());
    let Request::TabRename(params) = next_request(&rx) else {
        panic!("expected a tab.rename");
    };
    assert_eq!(params.title, "ab");
    // an empty rename still clears the custom title (SPEC §7.2.5)
    let o = run_in_dir(d.path(), &p, &["tab", "rename", "T1", ""]);
    assert!(o.status.success());
    let Request::TabRename(params) = next_request(&rx) else {
        panic!("expected a tab.rename");
    };
    assert_eq!(params.title, "");
}

#[test]
fn tab_new_refuses_a_tab_in_run_before_contacting_the_app() {
    // No server at this path: a connection error would prove the app was contacted.
    let missing = "/nonexistent/flaude-test.sock";
    let o = bin()
        .arg("--socket")
        .arg(missing)
        .args(["tab", "new", "--run", "git\tco"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.contains("control character"), "{stderr}");
    assert!(!stderr.contains("cannot connect"), "{stderr}");
}

#[test]
fn socket_discovery() {
    let d = short_dir();
    let run_dir = d.path().join("run");
    std::fs::create_dir(&run_dir).unwrap();
    let o = bin()
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("ping")
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("no running Flaude"));
    // one live socket (our pid)
    let p = flaude_proto::paths::socket_path(&run_dir, std::process::id());
    let (_s, _rx) = start_server(&p);
    let o = bin()
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("ping")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // second live socket (parent pid is alive too) -> ambiguity error
    let ppid = std::os::unix::process::parent_id();
    let p2 = flaude_proto::paths::socket_path(&run_dir, ppid);
    let (_s2, _rx2) = start_server(&p2);
    let o = bin()
        .arg("--run-dir")
        .arg(&run_dir)
        .arg("ping")
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--socket"));
}

fn backups(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.contains(".bak-"))
        .collect()
}

const ORIGINAL_SETTINGS: &str = "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Stop\": [\n      {\n        \"hooks\": [\n          {\n            \"type\": \"command\",\n            \"command\": \"say done\"\n          }\n        ]\n      }\n    ]\n  }\n}\n";

fn run_with_settings(args: &[&str], file: &Path) -> Output {
    bin()
        .args(args)
        .arg("--settings")
        .arg(file)
        .output()
        .unwrap()
}

#[test]
fn dry_run_prints_diff_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, ORIGINAL_SETTINGS).unwrap();

    let output = run_with_settings(&["install-hooks", "claude", "--dry-run"], &file);

    assert!(output.status.success());
    assert!(out(&output).contains("+") && out(&output).contains("FLAUDE_CTL"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), ORIGINAL_SETTINGS);
    assert!(backups(dir.path()).is_empty());
}

#[test]
fn install_backs_up_is_idempotent_and_uninstall_restores() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, ORIGINAL_SETTINGS).unwrap();

    let output = run_with_settings(&["install-hooks", "claude"], &file);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let installed = std::fs::read_to_string(&file).unwrap();
    assert!(installed.contains("FLAUDE_CTL") && installed.contains("say done"));
    let backup_names = backups(dir.path());
    assert_eq!(backup_names.len(), 1);
    let backup_text = std::fs::read_to_string(dir.path().join(&backup_names[0])).unwrap();
    assert_eq!(backup_text, ORIGINAL_SETTINGS);

    // Second install: no change and no new backup.
    assert!(
        run_with_settings(&["install-hooks", "claude"], &file)
            .status
            .success()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), installed);
    assert_eq!(backups(dir.path()).len(), 1);

    // Uninstall restores the original text exactly.
    assert!(
        run_with_settings(&["uninstall-hooks", "claude"], &file)
            .status
            .success()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), ORIGINAL_SETTINGS);
}

#[test]
fn install_creates_missing_file_and_default_path_honors_env() {
    let home = tempfile::tempdir().unwrap();
    let cfg = home.path().join("cfgdir");
    let o = bin()
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", &cfg)
        .args(["install-hooks", "claude"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cfg.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["hooks"].as_object().unwrap().len(), 12);
    assert!(v["hooks"].get("SubagentStart").is_some());
    assert!(!home.path().join(".claude").exists());
    // the Codex installer is gone (SPEC §1.2.7): `codex` is no longer an agent argument
    let o = bin()
        .env("HOME", home.path())
        .args(["install-hooks", "codex"])
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(!home.path().join(".codex").exists());
    // uninstall of a missing file is a no-op
    let o = bin()
        .env("HOME", home.path())
        .args(["uninstall-hooks", "claude"])
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(!home.path().join(".claude").exists());
}

#[test]
fn invalid_json_refused() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("settings.json");
    std::fs::write(&f, "{ nope").unwrap();
    for sub in ["install-hooks", "uninstall-hooks"] {
        let o = bin()
            .args([sub, "claude"])
            .arg("--settings")
            .arg(&f)
            .output()
            .unwrap();
        assert!(!o.status.success());
        assert!(String::from_utf8_lossy(&o.stderr).contains("not valid JSON"));
    }
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ nope");
    assert!(backups(d.path()).is_empty());
}

// --- status-line bridge (SPEC §3.11) -------------------------------------------------------

fn b64(text: &str) -> String {
    flaude_ctl::base64::encode(text.as_bytes())
}

/// A server that records every `session.info` it receives.
fn start_info_server(path: &Path) -> (Server, Receiver<SessionInfoParams>) {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let (info_tx, info_rx) = mpsc::channel();
    let server = Server::bind(path, tx).unwrap();
    std::thread::spawn(move || {
        for (req, resp) in rx {
            if let Request::SessionInfo(params) = req {
                let _ = info_tx.send(params);
            }
            resp.ok_empty();
        }
    });
    (server, info_rx)
}

/// The docs' status-line JSON, with a free-text field that must not travel.
const STATUS_JSON: &str = r#"{"cwd":"/Users/x/proj","session_id":"s1","session_name":"Auth refactor","transcript_path":"/Users/x/.claude/projects/p/s1.jsonl","model":{"id":"claude-opus-5-5","display_name":"Opus"},"context_window":{"used_percentage":8}}"#;

#[test]
fn statusline_chains_stdout_stdin_and_exit_status_unchanged() {
    // outside Flaude (no env): the wrapped command sees the same stdin and its output
    // and exit status come back exactly
    let o = run_with_stdin(
        bin().args(["statusline", "--chain-b64", &b64("cat; echo; exit 3")]),
        STATUS_JSON.as_bytes(),
    );
    assert_eq!(o.status.code(), Some(3));
    // `cat` passes the JSON through, `echo` adds the one newline
    assert_eq!(out(&o), format!("{STATUS_JSON}\n"));
    assert!(o.stderr.is_empty());
    // a command that ignores stdin works too, and nothing else is printed
    let o = run_with_stdin(
        bin().args([
            "statusline",
            "--chain-b64",
            &b64("printf '%s' \"$((6*7))\""),
        ]),
        STATUS_JSON.as_bytes(),
    );
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(out(&o), "42");
    // a command killed by a signal is a failure, not a success
    let o = run_with_stdin(
        bin().args(["statusline", "--chain-b64", &b64("kill -TERM $$")]),
        STATUS_JSON.as_bytes(),
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(out(&o).is_empty());
}

#[test]
fn statusline_without_a_wrapped_command_prints_nothing() {
    for input in [STATUS_JSON.as_bytes(), b"".as_slice()] {
        let o = run_with_stdin(bin().args(["statusline"]), input);
        assert_eq!(o.status.code(), Some(0));
        assert!(o.stdout.is_empty() && o.stderr.is_empty());
    }
    // an argument that is not base64 is ignored: still nothing, still exit 0
    let o = run_with_stdin(
        bin().args(["statusline", "--chain-b64", "not base64!"]),
        b"{}",
    );
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
}

#[test]
fn the_installed_command_runs_the_bridge_or_the_original_command() {
    // The command exactly as install-statusline writes it, run through `sh -c`.
    let ctl = env!("CARGO_BIN_EXE_flaude-ctl");
    let command = flaude_ctl::statusline::bridge_command(ctl, Some("printf original"));
    // binary present: the bridge runs (outside Flaude it only chains) and nothing else
    let o = run_with_stdin(Command::new("sh").arg("-c").arg(&command), b"{}");
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(out(&o), "original");
    // binary missing (app moved or deleted): the original command still runs
    let missing = "/nonexistent/flaude-ctl";
    let command = flaude_ctl::statusline::bridge_command(missing, Some("printf original"));
    let o = run_with_stdin(Command::new("sh").arg("-c").arg(&command), b"{}");
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(out(&o), "original");
    // no original command: a missing binary prints nothing, exit 0
    let command = flaude_ctl::statusline::bridge_command(missing, None);
    let o = run_with_stdin(Command::new("sh").arg("-c").arg(&command), b"{}");
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
}

#[test]
fn statusline_reports_typed_fields_to_the_app_and_still_chains() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, info) = start_info_server(&p);
    let o = run_with_stdin(
        bin()
            .env("FLAUDE_SOCKET", &p)
            .env("FLAUDE_TAB_ID", "tab-1")
            .args(["statusline", "--chain-b64", &b64("echo hello")]),
        STATUS_JSON.as_bytes(),
    );
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(out(&o), "hello\n");
    let params = info.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(params.tab_id, "tab-1");
    assert_eq!(params.agent.as_deref(), Some("claude"));
    assert_eq!(params.session_id.as_deref(), Some("s1"));
    assert_eq!(params.session_name.as_deref(), Some("Auth refactor"));
    assert_eq!(params.model.as_deref(), Some("Opus"));
}

#[test]
fn statusline_without_a_tab_id_only_chains() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, info) = start_info_server(&p);
    let o = run_with_stdin(
        bin()
            .env("FLAUDE_SOCKET", &p)
            .args(["statusline", "--chain-b64", &b64("echo hello")]),
        STATUS_JSON.as_bytes(),
    );
    assert_eq!(out(&o), "hello\n");
    // exactly one request per run: none arrives without the tab id
    assert!(info.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn statusline_without_a_session_name_still_reports_the_rest() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let (_s, info) = start_info_server(&p);
    // docs: absent until a custom or AI title exists
    let o = run_with_stdin(
        bin()
            .env("FLAUDE_SOCKET", &p)
            .env("FLAUDE_TAB_ID", "tab-2")
            .args(["statusline"]),
        br#"{"session_id":"s2","model":{"display_name":"Opus"}}"#,
    );
    assert!(o.stdout.is_empty());
    let params = info.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(params.tab_id, "tab-2");
    assert_eq!(params.session_name, None);
    assert_eq!(params.session_id.as_deref(), Some("s2"));
}

#[test]
fn statusline_never_waits_for_the_app() {
    // a dead socket: chains at once
    let d = short_dir();
    let dead = d.path().join("none.sock");
    let t = Instant::now();
    let o = run_with_stdin(
        bin()
            .env("FLAUDE_SOCKET", &dead)
            .env("FLAUDE_TAB_ID", "t")
            .args(["statusline", "--chain-b64", &b64("echo hello")]),
        b"{}",
    );
    assert_eq!((o.status.code(), out(&o).trim()), (Some(0), "hello"));
    assert!(
        t.elapsed() < Duration::from_millis(900),
        "{:?}",
        t.elapsed()
    );
    // an app that never answers: the chain still runs, within the budget
    let p = d.path().join("stuck.sock");
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let _server = Server::bind(&p, tx).unwrap();
    let held = std::thread::spawn(move || rx.recv_timeout(Duration::from_secs(3)).ok());
    let t = Instant::now();
    let o = run_with_stdin(
        bin()
            .env("FLAUDE_SOCKET", &p)
            .env("FLAUDE_TAB_ID", "t")
            .args(["statusline", "--chain-b64", &b64("echo hello")]),
        STATUS_JSON.as_bytes(),
    );
    assert_eq!((o.status.code(), out(&o).trim()), (Some(0), "hello"));
    assert!(
        t.elapsed() < Duration::from_millis(1500) && t.elapsed() > Duration::from_millis(250),
        "{:?}",
        t.elapsed()
    );
    let _ = held.join();
}

// --- status-line install / uninstall (SPEC §3.11.3) ---------------------------------------

/// A settings file exactly as `serde_json::to_string_pretty` renders it, so an uninstall can be
/// compared byte for byte.
fn settings_text(value: serde_json::Value) -> String {
    let mut text = serde_json::to_string_pretty(&value).unwrap();
    text.push('\n');
    text
}

/// A temp settings file holding `value`, as `serde_json::to_string_pretty` renders it, so an
/// uninstall can be compared byte for byte. Returns the dir, the path and the original text.
fn settings_with(value: serde_json::Value) -> (tempfile::TempDir, std::path::PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let original = settings_text(value);
    std::fs::write(&file, &original).unwrap();
    (dir, file, original)
}

/// The user's own status line, with extra fields that must survive the bridge.
fn user_status_line() -> serde_json::Value {
    serde_json::json!({
        "model": "opus",
        "statusLine": {
            "type": "command",
            "command": "~/.claude/statusline.sh",
            "padding": 2,
            "refreshInterval": 5
        }
    })
}

#[test]
fn statusline_dry_run_previews_the_diff_and_writes_nothing() {
    let (dir, file, original) = settings_with(user_status_line());
    let o = run_with_settings(&["install-statusline", "--dry-run"], &file);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out(&o).contains("statusline --chain-b64") && out(&o).contains("+"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(backups(dir.path()).is_empty());
}

#[test]
fn statusline_install_wraps_the_command_and_keeps_every_other_field() {
    let (dir, file, original) = settings_with(user_status_line());
    let o = run_with_settings(&["install-statusline"], &file);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out(&o).contains("installed the Flaude status-line bridge"));
    let installed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let slot = &installed["statusLine"];
    assert_eq!(slot["type"], "command");
    assert_eq!(slot["padding"], 2);
    assert_eq!(slot["refreshInterval"], 5);
    assert_eq!(installed["model"], "opus");
    let ctl = env!("CARGO_BIN_EXE_flaude-ctl");
    let wanted = flaude_ctl::statusline::bridge_command(ctl, Some("~/.claude/statusline.sh"));
    assert_eq!(slot["command"].as_str().unwrap(), wanted);
    // the fail-safe fallback carries the original command in plain text too
    assert!(wanted.ends_with(
        "; else\n~/.claude/statusline.sh\n # end of the fallback installed by Flaude\nfi"
    ));
    // the one backup is the untouched original
    let names = backups(dir.path());
    assert_eq!(names.len(), 1);
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&names[0])).unwrap(),
        original
    );
}

#[test]
fn statusline_install_is_idempotent() {
    let (dir, file, _original) = settings_with(user_status_line());
    assert!(
        run_with_settings(&["install-statusline"], &file)
            .status
            .success()
    );
    let o = run_with_settings(&["install-statusline"], &file);
    assert!(o.status.success());
    assert!(out(&o).contains("nothing to install (already installed)"));
    assert_eq!(backups(dir.path()).len(), 1);
}

#[test]
fn statusline_uninstall_restores_the_original_bytes_exactly() {
    let (_dir, file, original) = settings_with(user_status_line());
    assert!(
        run_with_settings(&["install-statusline"], &file)
            .status
            .success()
    );
    let o = run_with_settings(&["uninstall-statusline"], &file);
    assert!(o.status.success());
    assert!(out(&o).contains("uninstalled the Flaude status-line bridge"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    // and again: nothing to do, nothing changed
    let o = run_with_settings(&["uninstall-statusline"], &file);
    assert!(o.status.success());
    assert!(out(&o).contains("nothing to uninstall (no Flaude status line found)"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn statusline_install_on_a_file_without_a_status_line_then_uninstall() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let original =
        settings_text(serde_json::json!({"model": "opus", "permissions": {"allow": []}}));
    std::fs::write(&file, &original).unwrap();
    let ctl = env!("CARGO_BIN_EXE_flaude-ctl");
    assert!(
        run_with_settings(&["install-statusline"], &file)
            .status
            .success()
    );
    let installed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        installed["statusLine"],
        serde_json::json!({
            "type": "command",
            "command": flaude_ctl::statusline::bridge_command(ctl, None)
        })
    );
    assert_eq!(installed["permissions"]["allow"], serde_json::json!([]));
    assert!(
        run_with_settings(&["uninstall-statusline"], &file)
            .status
            .success()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    // an empty file works too, and uninstall leaves an empty object behind
    std::fs::write(&file, "").unwrap();
    assert!(
        run_with_settings(&["install-statusline"], &file)
            .status
            .success()
    );
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("statusline")
    );
    assert!(
        run_with_settings(&["uninstall-statusline"], &file)
            .status
            .success()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}\n");
}

#[test]
fn statusline_install_refuses_a_non_command_status_line() {
    let (dir, file, original) = settings_with(serde_json::json!({
        "statusLine": {"type": "static", "text": "hi"}
    }));
    let o = run_with_settings(&["install-statusline"], &file);
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("\"command\""),
        "{o:?}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(backups(dir.path()).is_empty());
}

#[test]
fn statusline_uninstall_leaves_a_non_command_status_line_alone() {
    let (_dir, file, original) = settings_with(serde_json::json!({
        "statusLine": {"type": "static", "text": "hi"}
    }));
    let o = run_with_settings(&["uninstall-statusline"], &file);
    assert!(o.status.success(), "a foreign status line is left alone");
    assert!(out(&o).contains("nothing to uninstall"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn statusline_refuses_invalid_json_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, "{ nope").unwrap();
    for sub in ["install-statusline", "uninstall-statusline"] {
        let o = run_with_settings(&[sub], &file);
        assert!(!o.status.success());
        assert!(String::from_utf8_lossy(&o.stderr).contains("not valid JSON"));
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ nope");
    assert!(backups(dir.path()).is_empty());
}

#[test]
fn statusline_default_path_and_coexistence_with_hooks() {
    let home = tempfile::tempdir().unwrap();
    let cfg = home.path().join("cfgdir");
    let o = bin()
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", &cfg)
        .args(["install-statusline"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let file = cfg.join("settings.json");
    assert!(file.exists() && !home.path().join(".claude").exists());
    // hooks go into the same file next to the bridge and survive its removal
    let o = bin()
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", &cfg)
        .args(["install-hooks", "claude"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let both: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(both["hooks"].as_object().unwrap().len(), 12);
    assert!(
        both["statusLine"]["command"]
            .as_str()
            .unwrap()
            .contains("statusline")
    );
    let o = bin()
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", &cfg)
        .args(["uninstall-statusline"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let hooks_only: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(hooks_only["hooks"].as_object().unwrap().len(), 12);
    assert!(hooks_only.get("statusLine").is_none());
    // without CLAUDE_CONFIG_DIR the default is ~/.claude/settings.json
    let o = bin()
        .env("HOME", home.path())
        .args(["install-statusline"])
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(home.path().join(".claude/settings.json").exists());
}
