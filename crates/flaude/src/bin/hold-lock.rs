//! Test helper, not part of the app bundle: hold the session's `instance.lock` until stdin
//! closes, so a UI test can launch a second Flaude and prove it is a guest (SPEC §3.17.4).
//! It touches nothing but the lock file.

use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

fn main() {
    let Some(dir) = std::env::args_os().nth(1) else {
        eprintln!("usage: hold-lock <state-dir>");
        std::process::exit(2);
    };
    let path = Path::new(&dir).join("instance.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .expect("open instance.lock");
    // SAFETY: `flock` reads a valid descriptor that `file` keeps open; no other precondition.
    let code = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if code != 0 {
        eprintln!("hold-lock: {}", io::Error::last_os_error());
        std::process::exit(1);
    }
    println!("held");
    // Park until the runner kills us (SIGKILL). Waiting on stdin would release the lock at
    // once in a non-interactive runner, where stdin is already at EOF.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
