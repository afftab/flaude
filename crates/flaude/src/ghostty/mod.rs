//! Safe wrapper around libghostty's embedding API (SPEC §4.3).
//!
//! All `ghostty_*` calls are made from this module and from `terminal_view`.
//! Everything here is main-thread only except the wakeup callback, which only
//! posts work to the main queue.

mod app;
mod callbacks;
pub(crate) use callbacks::deny_pending_for;
mod config;
pub(crate) mod config_text;
mod surface;

pub use app::App;
pub use callbacks::{Action, CloseTabMode, GotoTab, Target};
#[cfg(debug_assertions)]
pub use config::override_file_path;
pub use config::{Config, ConfigView, cleanup_own_layers, config_files};
pub use surface::{Surface, SurfaceHandle, SurfaceOptions};

use std::ffi::CString;
use std::path::PathBuf;

/// Resolve the Ghostty resources directory (`share/ghostty`).
///
/// Order: `FLAUDE_GHOSTTY_RESOURCES`, `<exe>/../Resources/ghostty` (app bundle),
/// then the dev fallback inside the repository's `vendor/.build`.
pub fn resources_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("FLAUDE_GHOSTTY_RESOURCES") {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let bundled = dir.join("../Resources/ghostty");
        if bundled.is_dir() {
            return bundled.canonicalize().unwrap_or(bundled);
        }
    }
    development_resources()
}

/// Debug builds run from the repository: the libghostty build's own resources directory.
#[cfg(debug_assertions)]
fn development_resources() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/.build/ghostty/share/ghostty")
}

/// A release build finds its resources only in the app bundle (or `FLAUDE_GHOSTTY_RESOURCES`):
/// a path into the builder's repository would be wrong on every other machine and would put
/// that machine's directory layout inside the binary.
#[cfg(not(debug_assertions))]
fn development_resources() -> PathBuf {
    PathBuf::new()
}

/// Process-wide libghostty initialisation. Must run once, before any other call.
pub fn init() -> Result<(), String> {
    let res = resources_dir();
    let res = res.canonicalize().unwrap_or(res);
    if !res.is_dir() {
        tracing::warn!("ghostty resources dir not found: {}", res.display());
        // A release build without its bundle resources cannot run a terminal: say so
        // instead of failing later in libghostty.
        #[cfg(not(debug_assertions))]
        return Err(
            "Ghostty's resources were not found in the app bundle. Reinstall Flaude.".to_string(),
        );
    }
    // Ghostty looks for `share/terminfo` as a sibling of `share/ghostty`.
    let terminfo = res.parent().map(|p| p.join("terminfo"));
    if let Some(t) = &terminfo
        && !t.is_dir()
    {
        tracing::warn!("terminfo dir not found next to resources: {}", t.display());
    }
    // SAFETY: called once on the main thread before any other thread uses the environment.
    unsafe { std::env::set_var("GHOSTTY_RESOURCES_DIR", &res) };

    let arg0 = CString::new("flaude").expect("static string");
    let mut argv = [
        arg0.as_ptr() as *mut std::os::raw::c_char,
        std::ptr::null_mut(),
    ];
    // SAFETY: argv has argc valid NUL-terminated entries and outlives the call.
    let rc = unsafe { ghostty_sys::ghostty_init(1, argv.as_mut_ptr()) };
    if rc != ghostty_sys::GHOSTTY_SUCCESS as i32 {
        return Err(format!("ghostty_init failed: {rc}"));
    }
    Ok(())
}

/// Copy a `ghostty_string_s` into a Rust `String` and free it.
///
/// # Safety
/// `s` must be a value returned by libghostty that has not been freed yet.
pub(crate) unsafe fn take_string(s: ghostty_sys::ghostty_string_s) -> String {
    let out = if s.ptr.is_null() || s.len == 0 {
        String::new()
    } else {
        // SAFETY: libghostty guarantees `ptr` points to `len` readable bytes.
        let bytes = unsafe { std::slice::from_raw_parts(s.ptr as *const u8, s.len) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    // SAFETY: matching free function for ghostty_string_s.
    unsafe { ghostty_sys::ghostty_string_free(s) };
    out
}
