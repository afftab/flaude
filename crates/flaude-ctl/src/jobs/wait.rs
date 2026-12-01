//! `wait`: block until the first listed job finishes or is lost (SPEC §3.19.1b), without a
//! sleep-poll loop. Every wake-up is exact: file events on the job folders (FSEvents), the
//! wrapper's death (kqueue `NOTE_EXIT` on the recorded pid), the pending grace expiring
//! (a computed deadline), and `--timeout`. After each wake-up the state on disk decides,
//! never the event itself.

use crate::jobs::root::jobs_root;
use crate::jobs::state::{JobState, PENDING_GRACE, job_state};
use crate::jobs::store::{self, JobPaths};
use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// The default wait (SPEC §3.19.1b), below the usual harness limit on a blocking shell
/// command; the caller calls `wait` again.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);

/// What `wait` was given on the command line.
pub struct WaitArgs {
    /// The job ids to watch; the first one to finish returns.
    pub ids: Vec<u64>,
    /// Give up with `<id> running` lines after this long.
    pub timeout: Duration,
}

/// How soon to look again while a running job has not recorded its wrapper's pid yet.
const PID_GAP_RECHECK: Duration = Duration::from_millis(100);

/// After a process exit the kernel may announce it a moment before the dying wrapper's lock
/// is released, so the disk can still say "running". Look again this often...
const SETTLE_RECHECK: Duration = Duration::from_millis(20);

/// ...for at most this long after an exit event.
const SETTLE_WINDOW: Duration = Duration::from_secs(1);

/// A reason to look at the jobs again. The disk decides what it means.
enum Wakeup {
    /// A file in a watched job folder changed.
    Files,
    /// A watched wrapper process died; which one does not matter, the folders tell.
    Exited,
}

impl Wakeup {
    fn is_exit(&self) -> bool {
        matches!(self, Wakeup::Exited)
    }
}

/// Wait for the first listed job to finish or be lost; print its line and return. At the
/// timeout every still-unfinished id gets an `<id> running` line and the exit stays 0
/// (SPEC §3.19.1b).
pub fn wait(args: WaitArgs) -> Result<(), String> {
    if args.ids.is_empty() {
        return Err("no job ids: wait takes at least one".to_string());
    }
    let root = jobs_root()?;
    check_ids(&root, &args.ids)?;
    let (sender, receiver) = mpsc::channel::<Wakeup>();
    let _watcher = watch_folders(&root, &args.ids, sender.clone())?;
    let exits = ExitWatcher::start(sender)?;
    let deadline = Instant::now() + args.timeout;
    let mut watched_pids: HashSet<u32> = HashSet::new();
    let mut settle_until = Instant::now();
    loop {
        // Register first, look second: a wrapper that dies after the registration raises an
        // event, and one that died before it (a zombie raises none) is seen by the look.
        register_pids(&exits, &root, &args.ids, &mut watched_pids);
        if let Some(line) = first_finished(&root, &args.ids) {
            println!("{line}");
            return Ok(());
        }
        let mut wake = wake_duration(&deadline, &root, &args.ids);
        if Instant::now() < settle_until {
            wake = wake.min(SETTLE_RECHECK);
        }
        match sleep_until_event(&receiver, wake, deadline) {
            Slept::Again { saw_exit } => {
                if saw_exit {
                    settle_until = Instant::now() + SETTLE_WINDOW;
                }
            }
            Slept::GaveUp => {
                report_still_running(&root, &args.ids);
                return Ok(());
            }
            Slept::Stopped => return Err("the watchers stopped".to_string()),
        }
    }
}

/// How one sleep in the wait loop ended.
enum Slept {
    /// Look at the jobs again; `saw_exit` when a wrapper's death was among the events.
    Again { saw_exit: bool },
    /// The `--timeout` deadline passed.
    GaveUp,
    /// Every sender is gone, so no event can ever come.
    Stopped,
}

/// Sleep for `wake`, or less when an event arrives. A timeout before the deadline just means
/// a computed wake-up (a pending job outliving its grace): the loop recomputes and returns.
fn sleep_until_event(receiver: &Receiver<Wakeup>, wake: Duration, deadline: Instant) -> Slept {
    match receiver.recv_timeout(wake) {
        Ok(first) => {
            let drained_exit = drain_saw_exit(receiver);
            Slept::Again {
                saw_exit: first.is_exit() || drained_exit,
            }
        }
        Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => Slept::GaveUp,
        Err(RecvTimeoutError::Timeout) => Slept::Again { saw_exit: false },
        Err(RecvTimeoutError::Disconnected) => Slept::Stopped,
    }
}

/// Every listed id must be a real job folder; `wait` cannot watch what is not there.
fn check_ids(root: &Path, ids: &[u64]) -> Result<(), String> {
    for id in ids {
        let paths = JobPaths::new(root, *id);
        if !paths.folder.is_dir() {
            return Err(format!("no such job {id}"));
        }
    }
    Ok(())
}

/// Empty the channel while several events arrive together: one recompute covers them all.
/// True when one of them was a process exit.
fn drain_saw_exit(receiver: &Receiver<Wakeup>) -> bool {
    let mut saw_exit = false;
    while let Ok(wakeup) = receiver.try_recv() {
        saw_exit |= wakeup.is_exit();
    }
    saw_exit
}

/// Watch every job folder for file events; the `notify` crate with FSEvents is already in
/// the workspace, so there is no polling loop anywhere in `wait`.
fn watch_folders(
    root: &Path,
    ids: &[u64],
    sender: Sender<Wakeup>,
) -> Result<notify::RecommendedWatcher, String> {
    use notify::Watcher;
    let handler = move |result: notify::Result<notify::Event>| {
        if result.is_ok() {
            let _ = sender.send(Wakeup::Files);
        }
    };
    let mut watcher = notify::recommended_watcher(handler)
        .map_err(|error| format!("cannot watch the job folders: {error}"))?;
    for id in ids {
        let folder = JobPaths::new(root, *id).folder;
        watcher
            .watch(&folder, notify::RecursiveMode::NonRecursive)
            .map_err(|error| format!("cannot watch {}: {error}", folder.display()))?;
    }
    Ok(watcher)
}

/// The line for the first listed job that has finished or been lost, if any.
fn first_finished(root: &Path, ids: &[u64]) -> Option<String> {
    let now = store::now_ms();
    for id in ids {
        let paths = JobPaths::new(root, *id);
        let Ok(state) = store::state_of(&paths, now) else {
            continue;
        };
        if !state.is_finished() {
            continue;
        }
        let exit = match state {
            JobState::Done(exit) => exit,
            JobState::Failed(exit) => exit,
            // A lost job has no exit to report.
            _ => -1,
        };
        let line = format!("{id} {} {exit} {}", state.name(), shown_result(&paths));
        return Some(line);
    }
    None
}

/// The result path as the caller can use it: absolute, with macOS's `/tmp` link resolved.
fn shown_result(paths: &JobPaths) -> String {
    if let Ok(path) = std::fs::canonicalize(paths.result()) {
        return path.display().to_string();
    }
    if let Ok(folder) = std::fs::canonicalize(&paths.folder) {
        return folder.join("result.md").display().to_string();
    }
    paths.result().display().to_string()
}

/// Watch the recorded wrapper of every running job for death, once per pid.
fn register_pids(exits: &ExitWatcher, root: &Path, ids: &[u64], watched: &mut HashSet<u32>) {
    let now = store::now_ms();
    for id in ids {
        let paths = JobPaths::new(root, *id);
        let Ok(state) = store::state_of(&paths, now) else {
            continue;
        };
        if state != JobState::Running {
            continue;
        }
        if let Some(pid) = store::read_pid(&paths)
            && watched.insert(pid)
        {
            exits.register(pid);
        }
    }
}

/// How long to sleep before looking again: until the timeout, or until the first pending
/// job outlives its grace (that turn to lost comes with no file event).
fn wake_duration(deadline: &Instant, root: &Path, ids: &[u64]) -> Duration {
    let now = store::now_ms();
    let mut wake = *deadline;
    for id in ids {
        let paths = JobPaths::new(root, *id);
        let Ok(facts) = store::read_facts(&paths, now) else {
            continue;
        };
        let state = job_state(facts);
        if state == JobState::Running && store::read_pid(&paths).is_none() {
            // The wrapper holds the lock but has not recorded its pid yet, so nothing can
            // announce its death: look again shortly. This window lasts microseconds.
            wake = wake.min(Instant::now() + PID_GAP_RECHECK);
        }
        if state != JobState::Pending || facts.age > PENDING_GRACE {
            continue;
        }
        // A job is lost only once it is OLDER than the grace (state.rs), so wake just after it.
        let grace_ends = Instant::now() + (PENDING_GRACE - facts.age) + Duration::from_millis(1);
        wake = wake.min(grace_ends);
    }
    wake.saturating_duration_since(Instant::now())
}

/// The `<id> running` lines at the timeout (SPEC §3.19.1b); the caller calls wait again.
fn report_still_running(root: &Path, ids: &[u64]) {
    let now = store::now_ms();
    for id in ids {
        let paths = JobPaths::new(root, *id);
        let unfinished = store::state_of(&paths, now)
            .map(|state| !state.is_finished())
            .unwrap_or(true);
        if unfinished {
            println!("{id} running");
        }
    }
}

/// Watches wrapper pids for death with a kqueue (`EVFILT_PROC`, `NOTE_EXIT`), the macOS
/// way to hear a `kill -9` without polling. A message only triggers a recompute: the pid
/// file exists for `kill` and this watcher, never for state decisions.
struct ExitWatcher {
    kq: i32,
    sender: Sender<Wakeup>,
}

impl ExitWatcher {
    /// Start the thread that blocks in `kevent` and forwards exits into `sender`.
    fn start(sender: Sender<Wakeup>) -> Result<ExitWatcher, String> {
        // SAFETY: kqueue() takes no arguments; -1 with errno on failure.
        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            return Err(format!(
                "cannot watch for process exits: {}",
                io::Error::last_os_error()
            ));
        }
        let pump_sender = sender.clone();
        let pump = move || pump_exits(kq, pump_sender);
        let thread = std::thread::Builder::new()
            .name("job-exit-watcher".to_string())
            .spawn(pump);
        if thread.is_err() {
            // SAFETY: no pump thread was started, so nobody else uses the descriptor.
            unsafe {
                libc::close(kq);
            }
            return Err("cannot start the exit watcher".to_string());
        }
        Ok(ExitWatcher { kq, sender })
    }

    /// Add one pid. A pid that is already gone is reported at once; the recompute decides.
    fn register(&self, pid: u32) {
        let change = libc::kevent {
            ident: pid as usize,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ENABLE,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: adding one filter to our own kqueue; kevent is thread-safe.
        let added = unsafe {
            libc::kevent(
                self.kq,
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if added < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            let _ = self.sender.send(Wakeup::Exited);
        }
    }
}

impl Drop for ExitWatcher {
    fn drop(&mut self) {
        // SAFETY: closing the descriptor this struct owns. The pump thread may stay in
        // kevent a moment longer; the waiting process is on its way out anyway.
        unsafe {
            libc::close(self.kq);
        }
    }
}

/// Block in kevent and forward every exit (the event's ident is the pid) until the queue
/// dies with the process or the descriptor closes.
fn pump_exits(kq: i32, sender: Sender<Wakeup>) {
    let mut events: [libc::kevent; 16] = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: reading events from our own kqueue with no timeout.
        let count = unsafe {
            libc::kevent(
                kq,
                std::ptr::null(),
                0,
                events.as_mut_ptr(),
                16,
                std::ptr::null(),
            )
        };
        if count < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        if count <= 0 {
            return;
        }
        let _ = sender.send(Wakeup::Exited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn an_exit_is_delivered_without_polling() {
        let (sender, receiver) = mpsc::channel::<Wakeup>();
        let exits = ExitWatcher::start(sender).unwrap();
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 0")
            .spawn()
            .unwrap();
        exits.register(child.id());
        let waited = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(waited, Wakeup::Exited));
        child.wait().unwrap();
    }

    #[test]
    fn a_pid_that_is_already_gone_is_reported_at_once() {
        let (sender, receiver) = mpsc::channel::<Wakeup>();
        let exits = ExitWatcher::start(sender).unwrap();
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 0")
            .spawn()
            .unwrap();
        child.wait().unwrap();
        exits.register(child.id());
        let waited = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(waited, Wakeup::Exited));
    }

    #[test]
    fn wait_needs_ids() {
        let error = wait(WaitArgs {
            ids: Vec::new(),
            timeout: DEFAULT_TIMEOUT,
        })
        .err()
        .unwrap();
        assert!(error.contains("no job ids"), "{error}");
    }

    #[test]
    fn an_unknown_job_is_an_error() {
        let t = tempfile::tempdir().unwrap();
        let error = check_ids(t.path(), &[7]).err().unwrap();
        assert_eq!(error, "no such job 7");
        let folder = t.path().join("7");
        std::fs::create_dir(&folder).unwrap();
        check_ids(t.path(), &[7]).unwrap();
    }
}
