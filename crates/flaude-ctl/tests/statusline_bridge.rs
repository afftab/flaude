//! End-to-end tests for the status-line bridge (SPEC §3.11.3): the line the installer
//! writes must run for every kind of original command, and the wrapped command must get all
//! of stdin however large or late it is.

use flaude_proto::protocol::SessionInfoParams;
use flaude_proto::{Request, Responder, Server};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// The `flaude-ctl` the installer embeds: the test binary itself.
const CTL: &str = env!("CARGO_BIN_EXE_flaude-ctl");

/// Original commands that turned the earlier one-line fallback into a syntax error, and
/// others with characters a shell treats specially.
const ORIGINALS: [&str; 9] = [
    "~/sl.sh # mine",
    "sleep 0 &",
    "printf 'hi';",
    "cat \\",
    "echo a\necho b",
    "printf '%s' \"it's\"",
    "printf '%s %s' \"$HOME\" $((6*7))",
    "printf '%s' `printf backticks`",
    "printf '✓ ünïcödé → 日本'",
];

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_flaude-ctl"));
    c.env_clear().stdin(Stdio::null());
    c
}

/// Run `cmd` with `input` on its stdin and collect everything.
fn run_with_stdin(cmd: &mut Command, input: &[u8]) -> Output {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

/// Run `command` through `sh -c` with `input` on its stdin.
fn run_shell(command: &str, input: &[u8]) -> Output {
    run_with_stdin(Command::new("sh").arg("-c").arg(command), input)
}

/// A temp settings file holding `value` exactly as the installer renders JSON. Returns the
/// directory (removed when dropped), the path and the text.
fn settings_with(value: serde_json::Value) -> (tempfile::TempDir, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let mut text = serde_json::to_string_pretty(&value).unwrap();
    text.push('\n');
    std::fs::write(&file, &text).unwrap();
    (dir, file, text)
}

fn run_with_settings(args: &[&str], file: &Path) -> Output {
    bin()
        .args(args)
        .arg("--settings")
        .arg(file)
        .output()
        .unwrap()
}

/// The `statusLine.command` of `file`.
fn command_of(file: &Path) -> String {
    let root: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    root["statusLine"]["command"].as_str().unwrap().to_owned()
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

/// The status-line JSON, with a session id the bridge reports to the app.
const STATUS_JSON: &str = r#"{"session_id":"s1","session_name":"Auth refactor"}"#;

/// The chain `cat`, as `--chain-b64` carries it.
fn cat() -> String {
    flaude_ctl::base64::encode(b"cat")
}

#[test]
fn the_installed_line_runs_every_original_command_or_the_bridge() {
    let (dir, file, _text) = settings_with(serde_json::json!({"model": "opus"}));
    let (_server, infos) = start_info_server(&dir.path().join("s.sock"));
    for original in ORIGINALS {
        std::fs::write(
            &file,
            serde_json::to_string_pretty(&serde_json::json!({
                "statusLine": {"type": "command", "command": original}
            }))
            .unwrap(),
        )
        .unwrap();
        let out = run_with_settings(&["install-statusline"], &file);
        assert!(out.status.success(), "{original:?}: {:?}", out.stderr);
        let installed = command_of(&file);
        assert!(
            installed.contains(&format!("; else\n{original}\n")),
            "{original:?}: {installed}"
        );
        // with the binary gone the user's own command runs, exactly as it would alone
        let missing = installed.replace(CTL, "/nonexistent/flaude-ctl");
        assert_ne!(missing, installed);
        let direct = run_shell(original, STATUS_JSON.as_bytes());
        let fallback = run_shell(&missing, STATUS_JSON.as_bytes());
        assert_eq!(fallback.status.code(), direct.status.code(), "{original:?}");
        assert_eq!(fallback.stdout, direct.stdout, "{original:?}");
        // with the binary present the bridge runs (the app hears about the session) and
        // then chains
        let out = run_with_stdin(
            Command::new("sh")
                .arg("-c")
                .arg(&installed)
                .env("FLAUDE_SOCKET", dir.path().join("s.sock"))
                .env("FLAUDE_TAB_ID", "tab-1"),
            STATUS_JSON.as_bytes(),
        );
        // the chained command's own exit status and output come through unchanged
        assert_eq!(out.status.code(), direct.status.code(), "{original:?}");
        assert_eq!(out.stdout, direct.stdout, "{original:?}");
        let info = infos
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_else(|_| panic!("no session.info for {original:?}"));
        assert_eq!(info.session_id.as_deref(), Some("s1"));
        // uninstall puts the original command back
        let out = run_with_settings(&["uninstall-statusline"], &file);
        assert!(out.status.success(), "{original:?}");
        assert_eq!(command_of(&file), original);
    }
}

#[test]
fn install_then_uninstall_restores_the_file_byte_for_byte() {
    for original in ORIGINALS {
        let (_dir, file, text) = settings_with(serde_json::json!({
            "model": "opus",
            "statusLine": {"type": "command", "command": original, "padding": 2}
        }));
        let out = run_with_settings(&["install-statusline"], &file);
        assert!(out.status.success(), "{original:?}: {:?}", out.stderr);
        assert_ne!(std::fs::read_to_string(&file).unwrap(), text);
        // installing again changes nothing
        let once = std::fs::read_to_string(&file).unwrap();
        let out = run_with_settings(&["install-statusline"], &file);
        assert!(out.status.success(), "{:?}", out.stderr);
        assert!(String::from_utf8_lossy(&out.stdout).contains("nothing to install"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), once);
        let out = run_with_settings(&["uninstall-statusline"], &file);
        assert!(out.status.success(), "{original:?}");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            text,
            "{original:?}"
        );
    }
}

/// The second-generation installed line (everything on one line), as an upgrade finds it.
fn second_generation(ctl: &str, chain: &str) -> String {
    format!(
        "if [ -x {ctl} ]; then {ctl} statusline --chain-b64 {}; else {chain}; fi",
        flaude_ctl::base64::encode(chain.as_bytes())
    )
}

#[test]
fn uninstall_restores_both_earlier_generations_byte_for_byte() {
    for original in ORIGINALS {
        let plain = format!(
            "{CTL} statusline --chain-b64 {}",
            flaude_ctl::base64::encode(original.as_bytes())
        );
        for legacy in [
            plain,
            second_generation(CTL, original),
            second_generation("/moved/Flaude.app/flaude-ctl", original),
        ] {
            let (_dir, file, _text) = settings_with(serde_json::json!({
                "statusLine": {"type": "command", "command": legacy, "padding": 2}
            }));
            let out = run_with_settings(&["uninstall-statusline"], &file);
            assert!(out.status.success(), "{legacy}");
            let root: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(root["statusLine"]["command"], original, "{legacy}");
            assert_eq!(root["statusLine"]["padding"], 2);
        }
    }
}

#[test]
fn uninstall_keeps_the_fields_the_user_added_to_our_slot() {
    let (_dir, file, _text) = settings_with(serde_json::json!({"model": "opus"}));
    let out = run_with_settings(&["install-statusline"], &file);
    assert!(out.status.success());
    let ours = command_of(&file);
    let (_dir, file, text) = settings_with(serde_json::json!({
        "statusLine": {"type": "command", "command": ours, "padding": 2, "refreshInterval": 5}
    }));
    let out = run_with_settings(&["uninstall-statusline"], &file);
    assert!(out.status.success(), "{:?}", out.stderr);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        serde_json::to_string_pretty(&serde_json::json!({
            "statusLine": {"padding": 2, "refreshInterval": 5}
        }))
        .unwrap()
            + "\n"
    );
    assert_ne!(std::fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn install_refuses_a_command_the_shell_cannot_parse() {
    let (_dir, file, text) = settings_with(serde_json::json!({
        "statusLine": {"type": "command", "command": "echo \"unterminated"}
    }));
    let out = run_with_settings(&["install-statusline"], &file);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("refusing to install the Flaude status-line bridge"),
        "{stderr}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    assert!(std::fs::read_dir(_dir.path()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".bak-")
    }));
}

/// Run `flaude-ctl statusline --chain-b64 cat`, feeding it `steps` in order: each step
/// writes its bytes, then waits `pause` before the next one; the pipe closes at the end.
fn run_chain_in_steps(steps: Vec<Vec<u8>>, pause: Duration) -> Output {
    let mut child = bin()
        .args(["statusline", "--chain-b64", &cat()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        for step in steps {
            stdin.write_all(&step).unwrap();
            std::thread::sleep(pause);
        }
        drop(stdin);
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    output
}

#[test]
fn the_wrapped_command_gets_all_of_a_stdin_larger_than_the_cap() {
    // well past the 512 KiB the bridge parses itself
    let pad = "x".repeat(2 * 1024 * 1024);
    let input = format!(r#"{{"session_id":"s1","pad":"{pad}"}}"#);
    let output = run_with_stdin(
        bin().args(["statusline", "--chain-b64", &cat()]),
        input.as_bytes(),
    );
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, input.as_bytes());
}

#[test]
fn the_wrapped_command_gets_stdin_that_closes_after_the_read_budget() {
    let tail = b"\n{\"later\":true}";
    // longer than the 1 s read budget: the bridge stops waiting, the command must not
    let output = run_chain_in_steps(
        vec![STATUS_JSON.as_bytes().to_vec(), tail.to_vec()],
        Duration::from_millis(1500),
    );
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, [STATUS_JSON.as_bytes(), tail].concat());
}

/// `head -c 10`, as `--chain-b64` carries it: reads a fixed amount and exits, whatever
/// happens to its stdin afterwards.
fn head_ten() -> String {
    flaude_ctl::base64::encode(b"head -c 10")
}

#[test]
fn the_wrapped_command_gets_stdin_that_never_closes() {
    let mut child = bin()
        .args(["statusline", "--chain-b64", &head_ten()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // written at once, but the pipe stays open: the bridge stops waiting after its budget
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(STATUS_JSON.as_bytes()).unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut seen = Vec::new();
        let _ = stdout.read_to_end(&mut seen);
        let _ = tx.send(seen);
    });
    let started = Instant::now();
    let Ok(seen) = rx.recv_timeout(Duration::from_secs(10)) else {
        child.kill().unwrap();
        panic!("the wrapped command never saw the stdin written before the budget");
    };
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    drop(stdin);
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0));
    assert_eq!(seen, &STATUS_JSON.as_bytes()[..10]);
}
