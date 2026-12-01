//! The control socket (SPEC §7.5): binds `flaude-<pid>.sock` and hands each request to the
//! main thread. The socket lives in the run directory, or in the short per-user fallback
//! directory when that path is too long for a unix socket address.
//!
//! `flaude_proto::Server` accepts connections on its own threads and sends `(Request,
//! Responder)` pairs into a channel. One forwarding thread blocks on that channel (no polling)
//! and re-posts each pair to the main queue, where the controller answers it. Payloads are only
//! ever read through the typed fields of `Request`.

use flaude_proto::paths;
use flaude_proto::{Request, Responder, Server};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Overrides the run directory (tests and scripted verification).
pub const RUN_DIR_ENV: &str = "FLAUDE_RUN_DIR";

/// The run directory: `$FLAUDE_RUN_DIR`, else the per-user default.
pub fn run_dir() -> Option<PathBuf> {
    match std::env::var_os(RUN_DIR_ENV).filter(|value| !value.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => paths::default_run_dir(),
    }
}

/// A running socket server; a detached thread forwards its requests.
pub struct Ipc {
    server: Server,
}

impl Ipc {
    /// Bind the control socket: in `run_dir` when its path fits the unix socket limit, else in
    /// the short per-user fallback directory (SPEC §7.5.1). Stale sockets are removed from both.
    pub fn start(
        run_dir: &Path,
        deliver: impl Fn(Request, Responder) + Send + 'static,
    ) -> io::Result<Ipc> {
        let uid = paths::current_uid();
        let fallback = paths::fallback_dir(uid);
        Ipc::start_with_fallback(run_dir, &fallback, uid, deliver)
    }

    /// Testable core with an explicit fallback directory (never the real `/tmp` one).
    fn start_with_fallback(
        run_dir: &Path,
        fallback: &Path,
        uid: u32,
        deliver: impl Fn(Request, Responder) + Send + 'static,
    ) -> io::Result<Ipc> {
        let pid = std::process::id();
        let dir = paths::decide_socket_dir(run_dir, pid, fallback);
        if dir == fallback {
            paths::ensure_secure_dir(&dir, uid)?;
        } else {
            paths::ensure_run_dir(&dir)?;
        }
        paths::cleanup_stale_both(run_dir, fallback);
        let socket = paths::socket_path(&dir, pid);
        let (tx, rx) = mpsc::channel::<(Request, Responder)>();
        let server = Server::bind(&socket, tx)?;
        // Detached: it ends when the last sender (connection threads) is gone.
        std::thread::Builder::new()
            .name("flaude-ipc-forward".into())
            .spawn(move || {
                for (request, responder) in rx {
                    deliver(request, responder);
                }
            })?;
        Ok(Ipc { server })
    }

    pub fn socket_path(&self) -> &Path {
        self.server.path()
    }

    /// Stop accepting and remove the socket file. Idempotent.
    pub fn shutdown(&mut self) {
        self.server.shutdown();
    }
}

impl Drop for Ipc {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// `flaude-ctl` next to the running executable (the bundle's `Contents/MacOS`, or `target/…`).
pub fn ctl_path_beside(exe: &Path) -> Option<PathBuf> {
    let candidate = exe.parent()?.join("flaude-ctl");
    candidate.is_file().then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flaude_proto::Client;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn socket_is_private_and_answers_ping() {
        let scratch = tempfile::tempdir().unwrap();
        let run = scratch.path().join("run");
        let mut ipc = Ipc::start(&run, |request, responder| {
            assert_eq!(request, Request::Ping);
            responder.ok_empty();
        })
        .unwrap();
        assert_eq!(mode_of(&run), 0o700);
        assert_eq!(mode_of(ipc.socket_path()), 0o600);
        let mut client = Client::connect(ipc.socket_path(), Duration::from_secs(2)).unwrap();
        client.call(Request::Ping).unwrap();
        let socket = ipc.socket_path().to_path_buf();
        ipc.shutdown();
        assert!(!socket.exists());
    }

    #[test]
    fn stale_sockets_are_removed_at_start() {
        let scratch = tempfile::tempdir().unwrap();
        let run = scratch.path().join("run");
        paths::ensure_run_dir(&run).unwrap();
        let stale = paths::socket_path(&run, 2_000_000_000);
        std::fs::write(&stale, b"").unwrap();
        let _ipc = Ipc::start(&run, |_, responder| responder.ok_empty()).unwrap();
        assert!(!stale.exists());
    }

    #[test]
    fn a_run_dir_too_long_for_a_socket_falls_back() {
        let scratch = tempfile::tempdir().unwrap();
        // Long enough that <dir>/flaude-<pid>.sock exceeds the unix socket path limit.
        let too_long = scratch.path().join("x".repeat(90)).join("run");
        let fallback = scratch.path().join("fb");
        let mut ipc = Ipc::start_with_fallback(
            &too_long,
            &fallback,
            paths::current_uid(),
            |request, responder| {
                assert_eq!(request, Request::Ping);
                responder.ok_empty();
            },
        )
        .unwrap();
        assert_eq!(
            ipc.socket_path(),
            paths::socket_path(&fallback, std::process::id())
        );
        assert!(!too_long.exists(), "the unusable run dir is not created");
        let mut client = Client::connect(ipc.socket_path(), Duration::from_secs(2)).unwrap();
        client.call(Request::Ping).unwrap();
        ipc.shutdown();
    }

    #[test]
    fn an_insecure_fallback_is_refused() {
        let scratch = tempfile::tempdir().unwrap();
        let too_long = scratch.path().join("x".repeat(90)).join("run");
        let fallback = scratch.path().join("fb");
        std::fs::write(&fallback, b"").unwrap();
        let started =
            Ipc::start_with_fallback(&too_long, &fallback, paths::current_uid(), |_, _| {});
        assert!(started.is_err());
    }

    #[test]
    fn ctl_is_found_beside_the_executable() {
        let scratch = tempfile::tempdir().unwrap();
        let exe = scratch.path().join("flaude");
        assert_eq!(ctl_path_beside(&exe), None);
        let ctl = scratch.path().join("flaude-ctl");
        std::fs::write(&ctl, b"").unwrap();
        assert_eq!(ctl_path_beside(&exe), Some(ctl));
    }
}
