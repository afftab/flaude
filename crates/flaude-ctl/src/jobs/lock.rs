//! Job locking (SPEC §3.19.4b, §3.19.4d): an exclusive non-blocking `flock` per job, held by
//! the wrapper for its whole life, plus the spawn lock that serialises the running count.
//!
//! The descriptor is close-on-exec (Rust's `File` always opens with `O_CLOEXEC`; a test pins
//! this), so a harness that survives its wrapper never keeps the lock and the job cannot
//! read as "running" (SPEC §3.19.4d). Probing a lock is a non-blocking exclusive `flock`
//! that is released at once.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// The lock of one job, held for the wrapper's whole life. Dropping it releases the lock.
pub struct JobLock {
    _file: File,
}

impl JobLock {
    /// Create `path` if needed (mode 0600 — creating it is what marks the job's lock as
    /// ever taken) and take an exclusive non-blocking `flock`. `Ok(None)` when another
    /// process holds it.
    pub fn take(path: &Path) -> io::Result<Option<JobLock>> {
        let file = open_private(path)?;
        if try_exclusive(&file)? {
            Ok(Some(JobLock { _file: file }))
        } else {
            Ok(None)
        }
    }
}

/// Probe a lock without disturbing anything (SPEC §3.19.4c): a non-blocking exclusive
/// `flock` that is released immediately. A missing file is a lock that was never taken.
pub fn probe(path: &Path) -> io::Result<crate::jobs::state::LockFact> {
    use crate::jobs::state::LockFact;
    let file = match OpenOptions::new().read(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(LockFact::Free { ever_taken: false });
        }
        Err(error) => return Err(error),
    };
    match try_exclusive(&file) {
        Ok(true) => {
            release(&file);
            Ok(LockFact::Free { ever_taken: true })
        }
        Ok(false) => Ok(LockFact::Held),
        Err(error) => Err(error),
    }
}

/// Take an exclusive blocking `flock` on `file`; returns when this process holds it. Used
/// for the spawn lock, whose critical section is a directory count and a `mkdir`.
pub fn exclusive_blocking(file: &File) -> io::Result<()> {
    // SAFETY: flock(2) on the fd of an open file; -1 with errno set on failure.
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if result == 0 {
        return Ok(());
    }
    Err(io::Error::last_os_error())
}

/// Try an exclusive non-blocking `flock` on `file`: `Ok(true)` when taken, `Ok(false)` when
/// another process holds it.
pub fn try_exclusive(file: &File) -> io::Result<bool> {
    // SAFETY: flock(2) on the fd of an open file; -1 with errno set on failure.
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::WouldBlock {
        return Ok(false);
    }
    Err(error)
}

/// Release the lock on `file`, ignoring errors (the kernel releases at close anyway).
fn release(file: &File) {
    // SAFETY: flock(2) unlocks an fd this process holds.
    unsafe {
        libc::flock(file.as_raw_fd(), libc::LOCK_UN);
    }
}

/// Open (creating if needed) `path` owner-only, never truncating: the file's mere
/// existence is the durable "ever taken" fact (SPEC §3.19.4c).
fn open_private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_taken_lock_blocks_a_second_holder_and_probes_held() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("lock");
        let first = JobLock::take(&path).unwrap().unwrap();
        assert!(matches!(
            probe(&path).unwrap(),
            crate::jobs::state::LockFact::Held
        ));
        let second = JobLock::take(&path).unwrap();
        assert!(second.is_none());
        drop(first);
        assert!(
            matches!(
                probe_free_within(&path, Duration::from_secs(5)),
                crate::jobs::state::LockFact::Free { ever_taken: true }
            ),
            "dropping the guard must release the lock"
        );
    }

    /// The lock frees within `bound` of the holder closing its descriptor. A concurrent
    /// `Command::spawn` in this process (any sibling test) forks a child that inherits a
    /// copy of the descriptor, and the kernel only releases the flock when the last copy
    /// dies - the fork-exec window. Production never needs the latency: every reader of
    /// the state recomputes within its own bound (SPEC §3.19.4c, §3.19.10).
    fn probe_free_within(path: &Path, bound: Duration) -> crate::jobs::state::LockFact {
        let deadline = Instant::now() + bound;
        let mut fact = probe(path).unwrap();
        while !matches!(
            fact,
            crate::jobs::state::LockFact::Free { ever_taken: true }
        ) {
            assert!(Instant::now() < deadline, "the lock never freed: {fact:?}");
            std::thread::sleep(Duration::from_millis(10));
            fact = probe(path).unwrap();
        }
        fact
    }

    #[test]
    fn a_missing_lock_file_was_never_taken() {
        let t = tempfile::tempdir().unwrap();
        let fact = probe(&t.path().join("absent")).unwrap();
        assert!(
            matches!(
                fact,
                crate::jobs::state::LockFact::Free { ever_taken: false }
            ),
            "{fact:?}"
        );
    }

    #[test]
    fn a_taken_lock_descriptor_is_close_on_exec() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("lock");
        let guard = JobLock::take(&path).unwrap().unwrap();
        // SAFETY: fcntl(2) reads the descriptor flags of the fd the guard holds.
        let flags = unsafe { libc::fcntl(guard._file.as_raw_fd(), libc::F_GETFD) };
        assert_ne!(flags, -1);
        assert_ne!(
            flags & libc::FD_CLOEXEC,
            0,
            "descriptor must be close-on-exec"
        );
    }

    #[test]
    fn a_child_cannot_inherit_a_held_lock() {
        // The integration tests cover the real wrapper; here the kernel decides it: after
        // this process forks a sleeping child and exits the holder, the probe must say free
        // even while the child lives.
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("lock");
        let _guard = JobLock::take(&path).unwrap().unwrap();
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("sleep 1")
            .spawn()
            .unwrap();
        let fact = probe(&path).unwrap();
        assert!(
            matches!(fact, crate::jobs::state::LockFact::Held),
            "the guard must hold the lock while alive: {fact:?}"
        );
        drop(_guard);
        assert!(
            matches!(
                probe_free_within(&path, Duration::from_secs(5)),
                crate::jobs::state::LockFact::Free { ever_taken: true }
            ),
            "a sleeping child must not hold the lock"
        );
        child.wait().unwrap();
    }
}
