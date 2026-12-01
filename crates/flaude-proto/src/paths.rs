//! Run directory and socket path helpers. All functions take explicit directories so tests can use temp dirs.
//!
//! A unix socket path is limited to ~104 bytes on macOS (`sun_path`). When the run dir makes the
//! socket path longer than [`MAX_SOCKET_PATH_BYTES`], [`decide_socket_dir`] moves the socket to a
//! short per-user fallback directory, which [`ensure_secure_dir`] validates before use because its
//! predictable `/tmp` location would otherwise be open to symlink and ownership tricks.
//!
//! Discovery only trusts a socket when a server still accepts connections on it (the pid in the
//! file name may have been reused), and only when the socket and the directory it sits in are
//! this user's own.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// Safety margin under the ~104-byte `sun_path` limit of a unix socket address.
pub const MAX_SOCKET_PATH_BYTES: usize = 100;

/// Default run dir: `~/Library/Application Support/Flaude/run`. `None` if `$HOME` is unset.
pub fn default_run_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join("Library/Application Support/Flaude/run"))
}

pub fn socket_path(run_dir: &Path, pid: u32) -> PathBuf {
    run_dir.join(format!("flaude-{pid}.sock"))
}

/// The real uid of this process.
pub fn current_uid() -> u32 {
    // SAFETY: getuid takes no arguments and cannot fail.
    unsafe { libc::getuid() }
}

/// The short per-user fallback directory: `/tmp/flaude-<uid>`.
pub fn fallback_dir(uid: u32) -> PathBuf {
    PathBuf::from(format!("/tmp/flaude-{uid}"))
}

/// Whether a socket path fits the unix socket address limit (with margin).
pub fn socket_path_fits(path: &Path) -> bool {
    path.as_os_str().as_encoded_bytes().len() <= MAX_SOCKET_PATH_BYTES
}

/// The directory `pid`'s socket should live in: `run_dir` if its socket path fits, else the
/// short `fallback`. A `FLAUDE_RUN_DIR` override that is too long falls back the same way.
pub fn decide_socket_dir(run_dir: &Path, pid: u32, fallback: &Path) -> PathBuf {
    let primary = socket_path(run_dir, pid);
    if socket_path_fits(&primary) {
        run_dir.to_path_buf()
    } else {
        fallback.to_path_buf()
    }
}

/// Parse `flaude-<pid>.sock` into the pid.
pub fn pid_from_socket_name(name: &str) -> Option<u32> {
    name.strip_prefix("flaude-")?
        .strip_suffix(".sock")?
        .parse()
        .ok()
}

/// Create the run dir (and parents) and force mode 0700 on the final component.
pub fn ensure_run_dir(run_dir: &Path) -> io::Result<()> {
    if let Some(parent) = run_dir.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::DirBuilder::new().mode(0o700).create(run_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    fs::set_permissions(run_dir, fs::Permissions::from_mode(0o700))
}

pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: kill with signal 0 only checks existence/permission.
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if r == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// What a connect probe of a socket path found.
#[derive(PartialEq, Debug)]
enum Probe {
    /// A server is listening there: live, whatever the pid in the name says.
    Live,
    /// Nothing listens there any more: stale, also when another process reused the pid.
    Refused,
    /// Not a socket, gone, or not ours to connect to: the pid decides after all.
    Unknown,
}

/// Connect to `path` and drop the connection at once: the kernel, not the pid in the file
/// name, says whether a server still listens there (pids get reused).
fn probe(path: &Path) -> Probe {
    match UnixStream::connect(path) {
        Ok(_) => Probe::Live,
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => Probe::Refused,
        Err(_) => Probe::Unknown,
    }
}

/// Whether a Flaude server listens at `path`. The connect probe decides; only when it cannot
/// tell does the pid rule apply.
fn socket_is_live(path: &Path, pid: u32) -> bool {
    match probe(path) {
        Probe::Live => true,
        Probe::Refused => false,
        Probe::Unknown => pid_alive(pid),
    }
}

/// The `flaude-<pid>.sock` entries of `dir` that are this user's own (by lstat, so a symlink
/// standing in for one is not followed). Anything else is ignored: never listed, never removed.
fn socket_entries(run_dir: &Path, uid: u32) -> Vec<(u32, PathBuf)> {
    let Ok(rd) = fs::read_dir(run_dir) else {
        return Vec::new();
    };
    let mut out: Vec<_> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let pid = pid_from_socket_name(e.file_name().to_str()?)?;
            let meta = fs::symlink_metadata(e.path()).ok()?;
            let ours = !meta.file_type().is_symlink() && meta.uid() == uid;
            ours.then_some((pid, e.path()))
        })
        .collect();
    out.sort();
    out
}

/// Remove sockets no server listens at any more. Returns the removed paths.
pub fn cleanup_stale(run_dir: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    for (pid, path) in socket_entries(run_dir, current_uid()) {
        if !socket_is_live(&path, pid) && fs::remove_file(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

/// Sockets in `run_dir` a server still listens at.
pub fn live_sockets(run_dir: &Path) -> Vec<PathBuf> {
    socket_entries(run_dir, current_uid())
        .into_iter()
        .filter(|(pid, path)| socket_is_live(path, *pid))
        .map(|(_, p)| p)
        .collect()
}

/// The fallback is a predictable `/tmp` path: its sockets are only used while it is still a
/// private directory of ours ([`validate_secure_dir`]). Otherwise it is not ours to trust
/// (or to clean), so it is skipped entirely.
fn fallback_is_private(fallback: &Path) -> bool {
    validate_secure_dir(fallback, current_uid()).is_ok()
}

/// Live sockets in both possible locations (run dir first, then the fallback).
pub fn live_sockets_both(run_dir: &Path, fallback: &Path) -> Vec<PathBuf> {
    let mut sockets = live_sockets(run_dir);
    if fallback != run_dir && fallback_is_private(fallback) {
        sockets.extend(live_sockets(fallback));
    }
    sockets
}

/// Remove dead-process sockets from both possible locations. Returns the removed paths.
pub fn cleanup_stale_both(run_dir: &Path, fallback: &Path) -> Vec<PathBuf> {
    let mut removed = cleanup_stale(run_dir);
    if fallback != run_dir && fallback_is_private(fallback) {
        removed.extend(cleanup_stale(fallback));
    }
    removed
}

/// Create `dir` for socket use and verify it is safe: a real directory (a symlink at the path
/// is rejected, never followed), owned by `uid`, mode 0700. Anything else is refused so the
/// predictable fallback path cannot be pre-created against us.
pub fn ensure_secure_dir(dir: &Path, uid: u32) -> io::Result<()> {
    let created = match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(e),
    };
    if created {
        // A umask with owner bits (e.g. 0400) would leave the mode below 0700; force it back.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    validate_secure_dir(dir, uid)
}

/// `dir` is a real directory owned by `uid` with mode exactly 0700 (lstat, never following links).
fn validate_secure_dir(dir: &Path, uid: u32) -> io::Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    if meta.uid() != uid {
        return Err(io::Error::other(format!(
            "{} is owned by uid {}, expected {uid}",
            dir.display(),
            meta.uid()
        )));
    }
    if meta.permissions().mode() & 0o7777 != 0o700 {
        return Err(io::Error::other(format!(
            "{} has mode {:o}, expected 700",
            dir.display(),
            meta.permissions().mode() & 0o7777
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(pid_from_socket_name("flaude-123.sock"), Some(123));
        assert_eq!(pid_from_socket_name("flaude-x.sock"), None);
        assert_eq!(pid_from_socket_name("other.sock"), None);
    }

    fn path_of_len(total: usize) -> PathBuf {
        // "<prefix>/flaude-<pid>.sock" ends up exactly `total` bytes.
        let tail = "/flaude-123.sock";
        assert!(total > tail.len());
        PathBuf::from(format!("{}{tail}", "a".repeat(total - tail.len())))
    }

    #[test]
    fn fit_margin_is_checked_in_bytes() {
        assert!(socket_path_fits(&path_of_len(100)));
        assert!(!socket_path_fits(&path_of_len(101)));
        assert!(socket_path_fits(Path::new("/tmp/fl")));
    }

    #[test]
    fn decide_uses_the_run_dir_when_it_fits() {
        let run = Path::new("/tmp/flaude-run");
        let fb = Path::new("/tmp/flaude-501");
        assert_eq!(decide_socket_dir(run, 123, fb), run);
    }

    #[test]
    fn decide_falls_back_when_the_run_dir_is_too_long() {
        let long = path_of_len(140);
        let fb = Path::new("/tmp/flaude-501");
        assert_eq!(decide_socket_dir(&long, 123, fb), fb);
        // A `FLAUDE_RUN_DIR` override is treated exactly the same way.
        let override_dir = PathBuf::from("/very/long/override/dir").join("x".repeat(90));
        assert_eq!(decide_socket_dir(&override_dir, 123, fb), fb);
    }

    #[test]
    fn secure_dir_is_created_private_and_owned() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("flaude-501");
        ensure_secure_dir(&dir, current_uid()).unwrap();
        let meta = fs::symlink_metadata(&dir).unwrap();
        assert!(meta.file_type().is_dir());
        assert_eq!(meta.uid(), current_uid());
        assert_eq!(meta.permissions().mode() & 0o7777, 0o700);
    }

    #[test]
    fn secure_dir_rejects_a_symlink() {
        let t = tempfile::tempdir().unwrap();
        let target = t.path().join("target");
        fs::create_dir(&target).unwrap();
        let link = t.path().join("flaude-501");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(ensure_secure_dir(&link, current_uid()).is_err());
        // The symlink itself must be untouched.
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn secure_dir_rejects_a_wrong_mode() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("flaude-501");
        fs::DirBuilder::new().mode(0o755).create(&dir).unwrap();
        assert!(ensure_secure_dir(&dir, current_uid()).is_err());
    }

    #[test]
    fn secure_dir_rejects_a_foreign_owner() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("flaude-501");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let not_us = current_uid().wrapping_add(1);
        assert!(ensure_secure_dir(&dir, not_us).is_err());
    }

    #[test]
    fn secure_dir_rejects_a_plain_file() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("flaude-501");
        fs::write(&dir, b"").unwrap();
        assert!(ensure_secure_dir(&dir, current_uid()).is_err());
    }

    use std::os::unix::net::UnixListener;

    /// Bind a socket at `path`; keep the listener for as long as the socket must stay live.
    fn live_socket(path: &Path) -> UnixListener {
        UnixListener::bind(path).unwrap()
    }

    /// Bind at `path` and drop the listener: the file stays and connect is refused, which is
    /// what a crashed Flaude leaves behind.
    fn dead_socket(path: &Path) {
        drop(UnixListener::bind(path).unwrap());
    }

    #[test]
    fn discovery_and_cleanup_cover_both_locations() {
        let run_dir = tempfile::tempdir().unwrap();
        let fallback = tempfile::tempdir().unwrap();
        // The product creates the fallback 0700; discovery insists on that.
        fs::set_permissions(fallback.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let me = std::process::id();
        let dead = 2_000_000_000;
        let run_live = socket_path(run_dir.path(), me);
        let run_dead = socket_path(run_dir.path(), dead);
        let fb_live = socket_path(fallback.path(), me);
        let fb_dead = socket_path(fallback.path(), dead);
        let _run_listener = live_socket(&run_live);
        dead_socket(&run_dead);
        let _fb_listener = live_socket(&fb_live);
        dead_socket(&fb_dead);
        assert_eq!(
            live_sockets_both(run_dir.path(), fallback.path()),
            vec![run_live.clone(), fb_live.clone()]
        );
        let removed = cleanup_stale_both(run_dir.path(), fallback.path());
        assert_eq!(removed.len(), 2);
        assert!(run_live.exists() && fb_live.exists());
        assert!(!run_dead.exists() && !fb_dead.exists());
    }

    #[test]
    fn a_stale_socket_whose_pid_was_reused_is_removed() {
        // The pid in the name is alive (it is this test process) but nothing listens on the
        // socket: not a live Flaude, so it must go instead of being discovered.
        let t = tempfile::tempdir().unwrap();
        let stale = socket_path(t.path(), std::process::id());
        dead_socket(&stale);
        assert!(live_sockets(t.path()).is_empty());
        assert_eq!(cleanup_stale(t.path()), vec![stale.clone()]);
        assert!(!stale.exists());
    }

    #[test]
    fn a_live_socket_whose_pid_is_dead_is_kept() {
        let t = tempfile::tempdir().unwrap();
        let live = socket_path(t.path(), 2_000_000_000);
        let _listener = live_socket(&live);
        assert_eq!(live_sockets(t.path()), vec![live.clone()]);
        assert!(cleanup_stale(t.path()).is_empty());
        assert!(live.exists());
    }

    #[test]
    fn a_symlinked_fallback_is_neither_listed_nor_cleaned() {
        let run_dir = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let live = socket_path(target.path(), std::process::id());
        let _listener = live_socket(&live);
        let dead = socket_path(target.path(), 2_000_000_000);
        dead_socket(&dead);
        let link = run_dir.path().join("fallback");
        std::os::unix::fs::symlink(target.path(), &link).unwrap();
        assert!(live_sockets_both(run_dir.path(), &link).is_empty());
        assert!(cleanup_stale_both(run_dir.path(), &link).is_empty());
        assert!(live.exists() && dead.exists());
    }

    #[test]
    fn a_world_readable_fallback_is_not_listed() {
        let run_dir = tempfile::tempdir().unwrap();
        let fallback = tempfile::tempdir().unwrap();
        let live = socket_path(fallback.path(), std::process::id());
        let _listener = live_socket(&live);
        fs::set_permissions(fallback.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(live_sockets_both(run_dir.path(), fallback.path()).is_empty());
        assert!(cleanup_stale_both(run_dir.path(), fallback.path()).is_empty());
        assert!(live.exists());
    }

    #[test]
    fn foreign_sockets_and_stand_ins_are_ignored() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("real.sock");
        let _real = live_socket(&real);
        // A symlink standing in for this process's socket, pointing at a live server.
        let link = socket_path(t.path(), std::process::id());
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(live_sockets(t.path()).is_empty());
        assert!(cleanup_stale(t.path()).is_empty());
        assert!(link.exists());
        // A real socket of ours, seen as another user would see it.
        let mine = socket_path(t.path(), 2_000_000_000);
        let _mine = live_socket(&mine);
        let not_us = current_uid().wrapping_add(1);
        assert!(socket_entries(t.path(), not_us).is_empty());
        assert_eq!(live_sockets(t.path()), vec![mine]);
    }

    #[test]
    fn run_dir_mode_and_cleanup() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("run");
        ensure_run_dir(&dir).unwrap();
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let me = std::process::id();
        let live = socket_path(&dir, me);
        let _listener = live_socket(&live);
        // pid very unlikely to exist
        let dead = socket_path(&dir, 2_000_000_000);
        dead_socket(&dead);
        fs::write(dir.join("unrelated.txt"), b"").unwrap();
        assert_eq!(live_sockets(&dir), vec![live.clone()]);
        assert_eq!(cleanup_stale(&dir), vec![dead.clone()]);
        assert!(live.exists() && !dead.exists() && dir.join("unrelated.txt").exists());
    }
}
