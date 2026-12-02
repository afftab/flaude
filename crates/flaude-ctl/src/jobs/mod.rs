//! Worker jobs (SPEC §3.19): private folders under one root, a lock-driven state machine
//! that never stores state, and the pieces behind `flaude-ctl spawn/wait/jobs/kill/run-job`.
//!
//! | module    | role |
//! |-----------|------|
//! | [`root`]  | find and verify the jobs root directory |
//! | [`state`] | the pure state table (SPEC §3.19.4c) |
//! | [`store`] | job folders, facts, `status`, listing, pruning, `kill` |
//! | [`lock`]  | the job flock and its close-on-exec descriptor |
//! | [`harness`] | the `[workers]` table and job limits from the config |
//! | [`display`] | worker tab title, start banner and end footer |
//! | [`feed`]  | a streaming harness's events as plain entries (live view) |
//! | [`run`]   | the wrapper process a worker tab runs |
//! | [`spawn`] | create a job and ask the app for its tab |
//! | [`wait`]  | block, event-driven, until a job ends |

pub mod display;
pub mod feed;
pub mod harness;
pub mod lock;
pub mod root;
pub mod run;
pub mod spawn;
pub mod state;
pub mod store;
pub mod wait;

use flaude_proto::paths;
use std::path::{Path, PathBuf};

/// Find the control socket the way every control request does: an explicit `--socket`,
/// else `$FLAUDE_SOCKET`, else the single live socket in the run dir (or the short
/// per-user fallback the app may have had to use for a too-long run dir path).
pub fn discover_socket(explicit: Option<&Path>, run_dir: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(socket) = explicit {
        return Ok(socket.to_path_buf());
    }
    if let Some(socket) = std::env::var_os("FLAUDE_SOCKET").filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(socket));
    }
    let run_dir = run_dir
        .map(Path::to_path_buf)
        .or_else(paths::default_run_dir)
        .ok_or("cannot locate run directory (HOME unset)")?;
    let fallback = paths::fallback_dir(paths::current_uid());
    let mut live = paths::live_sockets_both(&run_dir, &fallback);
    match live.len() {
        0 => Err(format!(
            "no running Flaude found (looked in {} and {})",
            run_dir.display(),
            fallback.display()
        )),
        1 => Ok(live.remove(0)),
        count => Err(format!(
            "{count} running Flaude instances found; pick one with --socket"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explicit_socket_wins() {
        let socket = discover_socket(Some(Path::new("/x/s.sock")), None).unwrap();
        assert_eq!(socket, Path::new("/x/s.sock"));
    }

    #[test]
    fn an_empty_run_dir_still_falls_back() {
        // Only the no-socket case can be tested without touching the user's run dir: a
        // run dir that exists but holds no live socket is a clear error.
        let t = tempfile::tempdir().unwrap();
        let error = discover_socket(None, Some(t.path())).err().unwrap();
        assert!(error.contains("no running Flaude found"), "{error}");
    }
}
