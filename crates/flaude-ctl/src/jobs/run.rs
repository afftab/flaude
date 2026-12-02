//! `run-job`: the wrapper process behind every worker tab (SPEC §3.19.4b, §3.19.4d). It
//! holds the job's lock for its whole life, runs the harness template via `/bin/sh -c` in
//! the job's working directory and its own process group, copies the harness's stdout to
//! `result.md` and to the terminal (a JSON event stream becomes plain entries, §3.19.13), forwards SIGTERM/SIGHUP to the harness's process group,
//! and writes `status` as its last act. There is no pid-based fallback and no retry: the
//! lock and `status` decide everything (SPEC §3.19.4).

use crate::jobs::display;
use crate::jobs::feed::{self, FeedEntry};
use crate::jobs::harness;
use crate::jobs::lock;
use crate::jobs::root::ensure_jobs_root;
use crate::jobs::state::Status;
use crate::jobs::store::{self, JobPaths, MAX_TASK_BYTES};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};

/// The harness's stdout is capped at this many bytes in `result.md`; past the cap, output
/// still reaches the terminal and the file gets a final marker line (SPEC §3.19.3).
const MAX_RESULT_BYTES: usize = 1024 * 1024;

/// The line appended to `result.md` when the cap cut the output off.
pub const TRUNCATED_MARKER: &str = "\n[flaude-ctl: output cut at 1048576 bytes]\n";

/// How long a debug-build test seam pauses the wrapper at its named point, long enough for
/// a chaos test to kill the wrapper exactly there (SPEC §3.19.10).
#[cfg(debug_assertions)]
const SEAM_PAUSE: std::time::Duration = std::time::Duration::from_secs(20);

/// The harness's process group (its own group, so a signal to it never touches the wrapper
/// or the tab's shell). Zero while no harness runs.
static HARNESS_PGID: AtomicI32 = AtomicI32::new(0);

/// Run one job as the wrapper. Returns the process exit code: the harness's own exit code,
/// 0 after a quiet exit (lock held elsewhere or `status` already there), 1 after an error.
pub fn run(job_id: u64) -> i32 {
    install_signal_forwarders();
    let root = match ensure_jobs_root() {
        Ok(root) => root,
        Err(error) => return fail(&error),
    };
    let paths = JobPaths::new(&root, job_id);
    if !paths.folder.is_dir() {
        return fail(&format!("no such job {job_id}"));
    }
    if paths.status().exists() {
        return 0;
    }
    debug_stop("before-lock", &paths.folder);
    let guard = match lock::JobLock::take(&paths.lock()) {
        Ok(Some(guard)) => guard,
        Ok(None) => return 0,
        Err(error) => return fail(&format!("cannot take the job lock: {error}")),
    };
    if let Err(error) = store::write_pid(&paths, std::process::id()) {
        return fail(&format!("cannot record the wrapper pid: {error}"));
    }
    debug_stop("after-lock", &paths.folder);
    let started = match start_harness(&paths) {
        Ok(started) => started,
        Err(code) => return code,
    };
    let began = std::time::Instant::now();
    let exit = stream_and_wait(started);
    print_footer(exit, began.elapsed());
    debug_stop("before-status", &paths.folder);
    if let Err(error) = store::write_status(&paths, status_for(exit)) {
        return fail(&format!("cannot write the job status: {error}"));
    }
    debug_stop("after-status", &paths.folder);
    drop(guard);
    exit
}

/// Print an error the way the CLI reports every other failure, and return its exit code.
fn fail(message: &str) -> i32 {
    eprintln!("flaude-ctl: {message}");
    1
}

/// The `status` text for the harness's exit code: zero means done (SPEC §3.19.4b).
fn status_for(exit: i32) -> Status {
    if exit == 0 {
        Status::Done(0)
    } else {
        Status::Failed(exit)
    }
}

/// The raw event stream is capped at this many bytes in `events.jsonl` (SPEC §3.19.13).
const MAX_EVENT_BYTES: usize = 8 * 1024 * 1024;

/// The harness process and its open `result.md` file, ready to be streamed. `events` is the
/// `events.jsonl` file of a harness that streams JSON events; `result.md` then holds the
/// worker's last reply instead of the raw stream.
struct Started {
    child: Child,
    result: File,
    events: Option<File>,
}

/// Read the job's facts back and start the harness (SPEC §3.19.2, §3.19.4b): the template
/// from the config's `[workers]` table, run by `/bin/sh -c` in the job's working directory
/// with its own process group. `Err` carries the wrapper's exit code.
fn start_harness(paths: &JobPaths) -> Result<Started, i32> {
    let meta = match store::read_meta(paths) {
        Ok(meta) => meta,
        Err(error) => return Err(fail(&format!("cannot read the job's meta.json: {error}"))),
    };
    let config = harness::config_path();
    let table = harness::load(config.as_deref());
    let Some(template) = table.template(&meta.harness) else {
        let shown = config
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "the config file".to_string());
        return Err(fail(&format!(
            "harness {} is not in [workers] of {shown}",
            meta.harness
        )));
    };
    let task = match std::fs::read_to_string(paths.task()) {
        Ok(task) if task.len() <= MAX_TASK_BYTES => task,
        Ok(task) => {
            return Err(fail(&format!(
                "task.md is {} bytes; the limit is {MAX_TASK_BYTES}",
                task.len()
            )));
        }
        Err(error) => return Err(fail(&format!("cannot read the task: {error}"))),
    };
    if !Path::new(&meta.cwd).is_dir() {
        return Err(fail(&format!(
            "the job's working directory {} is gone",
            meta.cwd
        )));
    }
    let result = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(paths.result())
    {
        Ok(file) => file,
        Err(error) => return Err(fail(&format!("cannot create result.md: {error}"))),
    };
    let child = match spawn_harness(template, &meta.cwd, &task, paths) {
        Ok(child) => child,
        Err(error) => return Err(fail(&format!("cannot start the harness: {error}"))),
    };
    print_banner(&meta.harness, &meta.cwd, &task);
    let events = open_events(paths, template);
    Ok(Started {
        child,
        result,
        events,
    })
}

/// Create `events.jsonl` when the template streams events (SPEC §3.19.13).
fn open_events(paths: &JobPaths, template: &str) -> Option<File> {
    if !feed::is_prime_stream(template) {
        return None;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(paths.events())
        .ok()
}

/// Say on the terminal what this tab is running (terminal only, never `result.md`).
fn print_banner(harness: &str, cwd: &str, task: &str) {
    let mut terminal = io::stdout();
    let _ = terminal.write_all(display::banner(harness, cwd, task).as_bytes());
    let _ = terminal.flush();
}

/// Say on the terminal how the harness ended.
fn print_footer(exit: i32, elapsed: std::time::Duration) {
    let mut terminal = io::stdout();
    let _ = terminal.write_all(display::footer(exit, elapsed).as_bytes());
    let _ = terminal.flush();
}

/// Build and start the `/bin/sh -c` command for one template.
fn spawn_harness(
    template: &str,
    cwd: &str,
    task: &str,
    paths: &JobPaths,
) -> std::io::Result<Child> {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(harness::build_command(template));
    command.current_dir(cwd);
    command.envs(harness::harness_env(task, &paths.task()));
    command.stdout(Stdio::piped());
    // SAFETY: the closure runs in the forked child before exec; setpgid(0, 0) is
    // async-signal-safe, and a caught signal handler does not survive exec, so `/bin/sh`
    // keeps its default dispositions.
    unsafe {
        command.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    HARNESS_PGID.store(child.id() as i32, Ordering::SeqCst);
    Ok(child)
}

/// Copy the harness's output until EOF, then reap the harness: plain stdout goes to the
/// terminal and `result.md`; an event stream goes through [`stream_events`].
fn stream_and_wait(mut started: Started) -> i32 {
    let pipe = started.child.stdout.take().expect("stdout was piped");
    match started.events.take() {
        Some(events) => stream_events(pipe, events, &mut started.result),
        None => copy_plain(pipe, &mut started.result),
    }
    let status = match started.child.wait() {
        Ok(status) => status,
        Err(error) => return fail(&format!("cannot reap the harness: {error}")),
    };
    exit_code(status)
}

/// Plain stdout to the terminal and `result.md`. `result.md` stops at the cap and gains a
/// marker line; stderr reaches only the terminal (it is inherited).
fn copy_plain(mut pipe: impl Read, result: &mut File) {
    let mut terminal = io::stdout();
    let mut buffer = [0u8; 8192];
    let mut written = 0usize;
    let mut dropped = 0usize;
    let mut file_failed = false;
    loop {
        let read = match pipe.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let _ = terminal.write_all(&buffer[..read]);
        let _ = terminal.flush();
        let keep = MAX_RESULT_BYTES.saturating_sub(written).min(read);
        written += keep;
        dropped += read - keep;
        if keep > 0 && !file_failed && result.write_all(&buffer[..keep]).is_err() {
            file_failed = true;
            let _ = writeln!(
                terminal,
                "flaude-ctl: cannot write result.md; output only on the terminal now"
            );
        }
    }
    if !file_failed && dropped > 0 {
        let _ = result.write_all(TRUNCATED_MARKER.as_bytes());
    }
}

/// An event stream: each line is kept raw in `events.jsonl` (capped), shown on the terminal
/// as plain entries the moment it arrives, and the last reply becomes `result.md`.
fn stream_events(pipe: impl Read, mut events: File, result: &mut File) {
    let mut terminal = io::stdout();
    let mut kept = 0usize;
    let mut last_reply: Option<String> = None;
    for line in BufReader::new(pipe).lines() {
        let Ok(line) = line else {
            break;
        };
        if kept + line.len() < MAX_EVENT_BYTES {
            kept += line.len() + 1;
            let _ = writeln!(events, "{line}");
        }
        for entry in feed::parse_prime_line(&line) {
            let _ = terminal.write_all(feed::terminal_text(&entry).as_bytes());
            if let FeedEntry::Reply(text) = entry {
                last_reply = Some(text);
            }
        }
        let _ = terminal.flush();
    }
    if let Some(reply) = last_reply {
        let _ = writeln!(result, "{reply}");
    }
}

/// The harness's exit code; a harness killed by a signal reports 128 + signal, the shell
/// convention.
fn exit_code(status: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

/// SIGTERM and SIGHUP (a closed tab hangs the terminal up) reach the harness's process
/// group and end the wrapper without a `status`, so the job reads as lost (SPEC §3.19.4c,
/// §3.19.4d). The forwarder runs while no harness has a group: then only the wrapper dies.
extern "C" fn forward_and_die(signal: libc::c_int) {
    let pgid = HARNESS_PGID.load(Ordering::SeqCst);
    if pgid > 0 {
        // SAFETY: kill(2) to the harness's process group; async-signal-safe.
        unsafe {
            libc::kill(-pgid, signal);
        }
    }
    // SAFETY: _exit is async-signal-safe and never returns.
    unsafe {
        libc::_exit(128 + signal);
    }
}

/// Install [`forward_and_die`] for the two signals a worker tab delivers.
fn install_signal_forwarders() {
    let handler = forward_and_die as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for signal in [libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: signal(3) installs the handler; the handler never returns, so the
        // syscall-restart semantics of sigaction are not needed.
        unsafe {
            libc::signal(signal, handler);
        }
    }
}

/// Test seam for the chaos cases of SPEC §3.19.10 (debug builds only): when
/// `FLAUDE_JOBS_STOP_AT` names this point, the wrapper drops a `.stop-<point>` marker in
/// the job folder and pauses there, giving a test the chance to kill it exactly then.
#[cfg(debug_assertions)]
fn debug_stop(point: &str, folder: &Path) {
    if std::env::var("FLAUDE_JOBS_STOP_AT").as_deref() != Ok(point) {
        return;
    }
    let marker = folder.join(format!(".stop-{point}"));
    let _ = std::fs::write(&marker, "");
    std::thread::sleep(SEAM_PAUSE);
}

/// Release builds have no seam.
#[cfg(not(debug_assertions))]
fn debug_stop(_point: &str, _folder: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn zero_is_done_and_anything_else_is_failed() {
        assert_eq!(status_for(0), Status::Done(0));
        assert_eq!(status_for(1), Status::Failed(1));
        assert_eq!(status_for(143), Status::Failed(143));
    }

    #[test]
    fn a_signalled_harness_reports_the_shell_convention() {
        // 9 = SIGKILL, reported by `sh`-style wrappers as 128 + 9.
        assert_eq!(exit_code(ExitStatus::from_raw(9)), 137);
        assert_eq!(exit_code(ExitStatus::from_raw(0)), 0);
        assert_eq!(exit_code(ExitStatus::from_raw(3 << 8)), 3);
    }
}
