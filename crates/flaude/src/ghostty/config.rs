//! `ghostty_config_t` wrapper (SPEC §4.3.2).
//!
//! Load order: Flaude's defaults, the user's Ghostty files, then Flaude's optional extra
//! config (`[ghostty] extra_config`), so the user's own settings beat the defaults and the
//! extra file beats both.
//!
//! Flaude's own layers are written per process (`defaults-<pid>.conf`, `override-<pid>.conf`)
//! and atomically (temp file + rename), so two instances running as the same user never
//! read a half-written layer of the other.

use super::config_text::{self, ConfigText};
use ghostty_sys as sys;
use std::ffi::{CStr, CString};
use std::os::raw::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Config {
    raw: sys::ghostty_config_t,
    /// Problems libghostty reported while loading (also logged).
    pub diagnostics: Vec<String>,
}

fn load_file(raw: sys::ghostty_config_t, path: &Path) {
    let Ok(c_path) = CString::new(path.to_string_lossy().as_bytes()) else {
        return;
    };
    // SAFETY: `raw` is a valid, not yet finalized config and `c_path` is NUL-terminated and
    // alive for the call.
    unsafe { sys::ghostty_config_load_file(raw, c_path.as_ptr()) };
}

/// Where this process's final override layer lives (`None` when the cache dir is not
/// writable).
#[cfg(debug_assertions)]
pub fn override_file_path() -> Option<PathBuf> {
    layer_file("override")
}

/// Counter telling apart the temp files of concurrent writes within one process.
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// `layer_dir()/<stem>-<pid>.conf`: one file per process. A guest and the owner run as the
/// same user and so share the directory, but never each other's layer (SPEC §3.17.4): each
/// reload reads what this process wrote, whatever the other instance resolved.
fn layer_file(stem: &str) -> Option<PathBuf> {
    let dir = layer_dir()?;
    Some(dir.join(format!("{stem}-{}.conf", std::process::id())))
}

/// Write `text` to `path` so no reader ever sees a torn file: into a unique temp file in the
/// same directory, then renamed over `path`. A reader that has the old file open keeps the
/// old bytes to the end, unlike with a truncating in-place write.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("{}-{unique}.tmp", std::process::id()));
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path)
}

/// The directory Flaude writes its own Ghostty layers to: `$FLAUDE_STATE_DIR/ghostty-layers`
/// (so test runs and parallel app instances never share a file), else the per-user cache
/// directory.
fn layer_dir() -> Option<PathBuf> {
    let dir = match std::env::var_os("FLAUDE_STATE_DIR") {
        Some(state) => PathBuf::from(state).join("ghostty-layers"),
        None => {
            // SAFETY: `getuid` has no preconditions.
            let uid = unsafe { libc::getuid() };
            std::env::temp_dir().join(format!("flaude-{uid}"))
        }
    };
    create_private_dir(&dir).ok()?;
    Some(dir)
}

/// Create `dir` (and missing parents) readable only by this user: the Ghostty layer files
/// sit under `$TMPDIR/flaude-<uid>`, which other local accounts could otherwise read. An
/// older run's directory is tightened as well.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        std::fs::DirBuilder::new().recursive(true).create(dir)
    }
}

/// Write the embedded Flaude defaults to a cache file Ghostty can read.
fn defaults_file() -> Option<PathBuf> {
    let path = layer_file("defaults")?;
    write_atomic(&path, config_text::DEFAULTS).ok()?;
    Some(path)
}

/// Write Flaude's final override layer to a cache file Ghostty can read: the `title` reset
/// (SPEC §4.3.2d) plus the resolved `theme = light:<L>,dark:<D>` pair (SPEC §3.14.4).
/// Loaded after every user file and after `extra_config`; the user's files are never edited.
fn override_file(themes: &crate::themes::ResolvedThemes) -> Option<PathBuf> {
    let path = layer_file("override");
    if path.is_none() {
        tracing::warn!("cannot write the Ghostty title override; static titles may freeze");
    }
    let path = path?;
    write_atomic(&path, &config_text::override_text(themes)).ok()?;
    Some(path)
}

/// Ghostty config files that influence the result, in load order (for the file watcher).
pub fn config_files(extra: Option<&Path>) -> Vec<PathBuf> {
    config_text::config_paths(extra)
}

/// Remove from `dir` every Flaude Ghostty layer or layer temp file whose owning pid `keep`
/// refuses, plus the legacy shared `defaults.conf`/`override.conf` (written before the
/// per-pid names; no live process owns them). Called with a `keep` that accepts live pids
/// at startup (dead instances leak one file pair per run) and with own-pid-only `keep` on
/// quit. Returns the removed paths. Any other file is never touched.
pub fn remove_layer_files(dir: &Path, keep: &dyn Fn(u32) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let stale = match layer_owner(&name) {
            LayerOwner::Legacy => true,
            LayerOwner::Pid(pid) => !keep(pid),
            LayerOwner::Foreign => false,
        };
        if stale && std::fs::remove_file(entry.path()).is_ok() {
            removed.push(entry.path());
        }
    }
    removed
}

/// What a file name in the layer directory belongs to.
enum LayerOwner {
    /// The shared `defaults.conf`/`override.conf` of an older Flaude: always stale.
    Legacy,
    /// A per-pid layer (`defaults-<pid>.conf`, `override-<pid>.conf`) or a leftover temp
    /// (`defaults-<pid>-<n>.tmp`); the value is the pid.
    Pid(u32),
    /// Anything else: not a layer file, never touched.
    Foreign,
}

/// Classify one file name of the layer directory.
fn layer_owner(name: &str) -> LayerOwner {
    if name == "defaults.conf" || name == "override.conf" {
        return LayerOwner::Legacy;
    }
    match layer_pid(name) {
        Some(pid) => LayerOwner::Pid(pid),
        None => LayerOwner::Foreign,
    }
}

/// The pid in `defaults-<pid>.conf`, `override-<pid>.conf` or a leftover temp
/// `defaults-<pid>-<n>.tmp`; `None` for names that are not one of these.
fn layer_pid(name: &str) -> Option<u32> {
    let stem = name.strip_suffix(".conf").or(name.strip_suffix(".tmp"))?;
    let stem = stem
        .strip_prefix("defaults-")
        .or(stem.strip_prefix("override-"))?;
    let pid = stem.split('-').next()?;
    pid.parse().ok()
}

/// Remove this process's own layer files: the normal quit and the signal exit both call it
/// so one launch leaves nothing behind.
pub fn cleanup_own_layers() {
    let Some(dir) = layer_dir() else {
        return;
    };
    let pid = std::process::id();
    remove_layer_files(&dir, &|other| other != pid);
}

/// Sweep layer files of pids that are no longer alive (and the legacy shared names) before
/// this process writes its own layers.
fn prune_stale_layers() {
    let Some(dir) = layer_dir() else {
        return;
    };
    let pid = std::process::id();
    remove_layer_files(&dir, &|other| {
        other == pid || flaude_proto::paths::pid_alive(other)
    });
}

impl Config {
    /// Load and finalize the config. `extra` is Flaude's `[ghostty] extra_config`; `themes`
    /// is the resolved light/dark pair for the final override layer (SPEC §3.14.4).
    pub fn load(extra: Option<&Path>, themes: &crate::themes::ResolvedThemes) -> Config {
        // Layers of dead processes would otherwise pile up one pair per run (SPEC §3.17.4's
        // shared directory holds every instance's files).
        prune_stale_layers();
        // SAFETY: plain constructor; the handle is freed in `Drop`.
        let raw = unsafe { sys::ghostty_config_new() };
        if let Some(path) = defaults_file() {
            load_file(raw, &path);
        }
        // SAFETY: `raw` is a valid, not yet finalized config.
        unsafe {
            sys::ghostty_config_load_default_files(raw);
            sys::ghostty_config_load_recursive_files(raw);
        }
        for path in config_text::extra_paths(extra) {
            load_file(raw, &path);
        }
        // The final layer: resets `title` after everything the user (and Flaude) loaded, so
        // terminal title changes reach the app again (SPEC §4.3.2d), and pins the resolved
        // light/dark pair so mode switches always change the terminal (SPEC §3.14.4).
        if let Some(path) = override_file(themes) {
            load_file(raw, &path);
        }
        // SAFETY: `raw` is a valid config; finalizing makes it readable.
        unsafe { sys::ghostty_config_finalize(raw) };
        let diagnostics = read_diagnostics(raw);
        for message in &diagnostics {
            tracing::warn!("ghostty config: {message}");
        }
        Config { raw, diagnostics }
    }

    pub fn raw(&self) -> sys::ghostty_config_t {
        self.raw
    }

    pub fn view(&self) -> ConfigView {
        ConfigView(self.raw)
    }
}

fn read_diagnostics(raw: sys::ghostty_config_t) -> Vec<String> {
    let mut messages = Vec::new();
    // SAFETY: `raw` is valid; indexes are bounded by the reported count and each message pointer
    // is a NUL-terminated string owned by the config.
    unsafe {
        let count = sys::ghostty_config_diagnostics_count(raw);
        for index in 0..count {
            let diagnostic = sys::ghostty_config_get_diagnostic(raw, index);
            if !diagnostic.message.is_null() {
                messages.push(
                    CStr::from_ptr(diagnostic.message)
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    messages
}

impl Drop for Config {
    fn drop(&mut self) {
        // SAFETY: we own `raw` and never use it afterwards.
        unsafe { sys::ghostty_config_free(self.raw) };
    }
}

/// A non-owning view of a config, valid only while the owner (or the callback that passed it)
/// is alive. Used for configs that libghostty hands to us in `CONFIG_CHANGE`.
#[derive(Clone, Copy)]
pub struct ConfigView(sys::ghostty_config_t);

impl ConfigView {
    /// # Safety
    /// `raw` must point to a live, finalized config for as long as the view is used.
    pub unsafe fn from_raw(raw: sys::ghostty_config_t) -> ConfigView {
        ConfigView(raw)
    }

    fn get<T>(&self, key: &str, out: &mut T) -> bool {
        // SAFETY: `out` is a valid out-pointer for the type that `key` holds; the key bytes are
        // passed with their length.
        unsafe {
            sys::ghostty_config_get(
                self.0,
                (out as *mut T).cast::<c_void>(),
                key.as_ptr().cast(),
                key.len(),
            )
        }
    }

    /// Read a color config value (e.g. `"background"`) as 0-255 RGB.
    pub fn get_color(&self, key: &str) -> Option<(u8, u8, u8)> {
        let mut color = sys::ghostty_config_color_s { r: 0, g: 0, b: 0 };
        if !self.get(key, &mut color) {
            return None;
        }
        Some((color.r, color.g, color.b))
    }

    /// Palette entry `index` (0-255).
    pub fn get_palette(&self, index: usize) -> Option<(u8, u8, u8)> {
        let mut palette = sys::ghostty_config_palette_s::default();
        if !self.get("palette", &mut palette) || index >= 256 {
            return None;
        }
        let color = palette.colors[index];
        Some((color.r, color.g, color.b))
    }

    /// Theme inputs (SPEC §3.7.2). Missing values stay `None`.
    pub fn theme_inputs(&self, extra: Option<&Path>) -> crate::theme::ThemeInputs {
        let text = ConfigText::load(extra);
        crate::theme::ThemeInputs {
            background: self.get_color("background"),
            foreground: self.get_color("foreground"),
            red: self.get_palette(1),
            green: self.get_palette(2),
            yellow: self.get_palette(3),
            font_family: text.primary("font-family").map(str::to_string),
            padding_y: text.padding_y(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each process has its own layer files, so a guest and the owner never rewrite each
    /// other's layer (the old `override.conf` was shared by both).
    #[test]
    fn layer_files_are_per_process() {
        let pid = std::process::id();
        let override_path = override_file_path().unwrap();
        assert_eq!(
            override_path.file_name().unwrap().to_str().unwrap(),
            format!("override-{pid}.conf")
        );
        let defaults = layer_file("defaults").unwrap();
        assert_eq!(
            defaults.file_name().unwrap().to_str().unwrap(),
            format!("defaults-{pid}.conf")
        );
        assert_eq!(defaults.parent(), override_path.parent());
    }

    /// A layer write replaces the file by rename: a reader that has it open keeps the old
    /// bytes (a truncating in-place write would change them under it), and no temp file is
    /// left behind.
    #[test]
    fn layer_write_replaces_the_file_instead_of_truncating() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("override-1.conf");
        write_atomic(&path, "theme = light:a,dark:b\n").unwrap();
        let mut open = std::fs::File::open(&path).unwrap();
        write_atomic(&path, "theme = light:c,dark:d\n").unwrap();
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut open, &mut seen).unwrap();
        assert_eq!(seen, "theme = light:a,dark:b\n");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = light:c,dark:d\n"
        );
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("override-1.conf")]);
    }

    /// A layer directory is created for this user only, even under a permissive umask.
    #[cfg(unix)]
    #[test]
    fn layer_directories_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("flaude-layer-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.join("ghostty-layers");
        create_private_dir(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Dead instances used to leave their layer files behind forever: the startup sweep
    /// (this is its exact `keep` rule) removes dead pids' files, keeps live ones and this
    /// process's own, and drops the legacy shared names. Anything else is never touched.
    #[test]
    fn stale_layer_files_are_pruned_but_live_ones_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mine = dir
            .path()
            .join(format!("defaults-{}.conf", std::process::id()));
        let live = dir.path().join("override-1.conf");
        let dead = dir.path().join("defaults-2000000000.conf");
        let dead_temp = dir.path().join("override-2000000000-7.tmp");
        let legacy = dir.path().join("override.conf");
        let stray = dir.path().join("notes.conf");
        for path in [&mine, &live, &dead, &dead_temp, &legacy, &stray] {
            std::fs::write(path, b"").unwrap();
        }
        let pid = std::process::id();
        let removed = remove_layer_files(dir.path(), &|other| {
            other == pid || flaude_proto::paths::pid_alive(other)
        });
        let mut removed = removed;
        let mut expected = vec![dead.clone(), dead_temp.clone(), legacy.clone()];
        removed.sort();
        expected.sort();
        assert_eq!(removed, expected);
        assert!(mine.exists() && live.exists() && stray.exists());
        assert!(!dead.exists() && !dead_temp.exists() && !legacy.exists());
    }

    /// The quit cleanup removes exactly this process's pair from the real layer directory,
    /// so one launch leaves nothing behind. A dead pid's file is not this process's to
    /// clean (the next startup sweep owns it) and is removed again here.
    #[test]
    fn cleanup_own_layers_removes_this_processs_files() {
        let defaults = layer_file("defaults").unwrap();
        let override_path = layer_file("override").unwrap();
        let dead = defaults.with_file_name(format!("override-{}.conf", 2_000_000_000_u32));
        for path in [&defaults, &override_path, &dead] {
            std::fs::write(path, b"").unwrap();
        }
        cleanup_own_layers();
        assert!(!defaults.exists() && !override_path.exists());
        assert!(
            dead.exists(),
            "a dead pid's files are not this process's to clean"
        );
        let _ = std::fs::remove_file(&dead);
    }
}
