//! Instance ownership (SPEC §3.17.4): one exclusive `flock` on `instance.lock` decides
//! whether this launch owns the session (restores and saves it) or is a guest (starts
//! fresh and never touches `state.json`).
//!
//! The lock file lives in the state directory, is created with mode 0600, and its file
//! descriptor stays open for the whole process life. The kernel releases the lock when the
//! process exits or crashes, so no stale-lock handling exists or is needed.

use std::fs::{File, OpenOptions};
use std::io;
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// Name of the lock file in the state directory.
pub const LOCK_FILE: &str = "instance.lock";
/// BSD `flock(2)`: exclusive, non-blocking.
const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

unsafe extern "C" {
    /// BSD `flock(2)`; declared here so the module needs no libc dependency.
    fn flock(fd: i32, operation: i32) -> i32;
}

/// Whether this process owns the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Took the lock: restores and saves the session.
    Owner,
    /// The lock was held: opens one fresh tab and writes nothing.
    Guest,
}

/// The held lock. Dropping it closes the descriptor and releases the lock.
pub struct Instance {
    /// Kept only so the descriptor (and with it the lock) stays open until drop.
    _file: File,
    role: Role,
}

impl Instance {
    /// Take the lock in `dir` (the directory is created when missing). The descriptor is
    /// kept for the process's whole life, which is what makes the lock crash-safe.
    pub fn acquire(dir: &Path) -> io::Result<Instance> {
        std::fs::create_dir_all(dir)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join(LOCK_FILE))?;
        let role = role_from(lock_exclusive(&file));
        Ok(Instance { _file: file, role })
    }

    pub fn role(&self) -> Role {
        self.role
    }
}

/// The pure half of the decision: taking the lock makes this the owner, a held lock makes
/// it a guest, and any other error also means "not the owner" (logged, never fatal).
pub fn role_from(result: io::Result<()>) -> Role {
    match result {
        Ok(()) => Role::Owner,
        Err(error) => {
            if error.kind() != ErrorKind::WouldBlock {
                tracing::warn!("instance lock unavailable: {error}");
            }
            Role::Guest
        }
    }
}

/// `flock(LOCK_EX | LOCK_NB)` on an open descriptor.
fn lock_exclusive(file: &File) -> io::Result<()> {
    // SAFETY: `flock` reads a valid descriptor that the `File` keeps open; the call has no
    // other preconditions and no ownership side effects.
    let code = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flaude-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_decision_maps_each_outcome_to_a_role() {
        assert_eq!(role_from(Ok(())), Role::Owner);
        let held = io::Error::from(ErrorKind::WouldBlock);
        assert_eq!(role_from(Err(held)), Role::Guest);
        let other = io::Error::from(ErrorKind::PermissionDenied);
        assert_eq!(role_from(Err(other)), Role::Guest);
    }

    #[test]
    fn the_same_process_cannot_take_the_lock_twice() {
        let dir = temp_dir("twice");
        let first = Instance::acquire(&dir).unwrap();
        assert_eq!(first.role(), Role::Owner);
        let second = Instance::acquire(&dir).unwrap();
        assert_eq!(second.role(), Role::Guest);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_lock_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("mode");
        let _instance = Instance::acquire(&dir).unwrap();
        let mode = std::fs::metadata(dir.join(LOCK_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The child half of the two-process test: this test binary re-executes itself with
    /// `--exact instance::tests::child_lock_holder` and `FLAUDE_LOCK_CHILD=<dir>`.
    #[test]
    fn child_lock_holder() {
        let Some(dir) = std::env::var_os("FLAUDE_LOCK_CHILD") else {
            return;
        };
        let dir = PathBuf::from(dir);
        let instance = Instance::acquire(&dir).expect("child takes the lock");
        assert_eq!(instance.role(), Role::Owner);
        // Tell the parent the lock is held, then hold it until stdin closes.
        let ready = dir.join("holder.ready");
        std::fs::write(&ready, b"held").unwrap();
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
    }

    /// Spawn a child that holds the lock in `dir`; returns once it reported readiness.
    fn spawn_holder(dir: &Path) -> Child {
        let exe = std::env::current_exe().unwrap();
        let child = Command::new(exe)
            .args([
                "--exact",
                "instance::tests::child_lock_holder",
                "--nocapture",
            ])
            .env("FLAUDE_LOCK_CHILD", dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the holder");
        let ready = dir.join("holder.ready");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !ready.exists() {
            assert!(Instant::now() < deadline, "the holder never took the lock");
            std::thread::sleep(Duration::from_millis(10));
        }
        child
    }

    /// Acquire until `dir`'s lock is free, failing at `deadline`.
    fn acquire_until_owner(dir: &Path, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let instance = Instance::acquire(dir).unwrap();
            if instance.role() == Role::Owner {
                return;
            }
            assert!(Instant::now() < deadline, "{what} did not release the lock");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_second_process_is_a_guest_until_the_owner_exits() {
        let dir = temp_dir("two-process");
        let mut child = spawn_holder(&dir);
        let guest = Instance::acquire(&dir).unwrap();
        assert_eq!(guest.role(), Role::Guest);
        // Closing the pipe makes the holder exit and the kernel release the lock.
        drop(child.stdin.take());
        acquire_until_owner(&dir, "exit");
        child.wait().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_killed_owner_releases_the_lock() {
        let dir = temp_dir("killed");
        let mut child = spawn_holder(&dir);
        let guest = Instance::acquire(&dir).unwrap();
        assert_eq!(guest.role(), Role::Guest);
        child.kill().unwrap();
        child.wait().unwrap();
        acquire_until_owner(&dir, "SIGKILL");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
