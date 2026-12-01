//! Event-driven config file watching (SPEC §4.3.2c): FSEvents via the `notify` crate, no polling.
//!
//! Editors often replace files atomically, so the *parent directories* are watched and events
//! are matched by canonical path (FSEvents reports real paths, without symlinks). Bursts of
//! events are debounced into one reload on the main queue.

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long to wait for a burst of events to settle before reloading.
const DEBOUNCE: Duration = Duration::from_millis(300);

static RELOAD_PENDING: AtomicBool = AtomicBool::new(false);
/// The sub-agent viewer's own debounce flag, so its events never swallow a config reload.
pub static VIEWER_PENDING: AtomicBool = AtomicBool::new(false);
/// The worker-job watcher's own debounce flag, so its events never swallow a config reload
/// (SPEC §3.19.6).
pub static JOBS_PENDING: AtomicBool = AtomicBool::new(false);

/// Keeps the OS watchers alive; dropping it stops watching.
pub struct FileWatcher {
    _watcher: RecommendedWatcher,
}

/// Coalesce events: the first one schedules a single deferred call on the main queue.
fn schedule_reload(on_change: fn(), pending: &'static AtomicBool) {
    if pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let queue = dispatch2::DispatchQueue::main();
    let when = dispatch2::DispatchTime::try_from(DEBOUNCE);
    let Ok(when) = when else {
        pending.store(false, Ordering::SeqCst);
        return;
    };
    let scheduled = queue.after(when, move || {
        pending.store(false, Ordering::SeqCst);
        on_change();
    });
    if scheduled.is_err() {
        pending.store(false, Ordering::SeqCst);
    }
}

/// Resolve `path` the way FSEvents reports it: every symlink in it (and `/tmp`, which is a
/// symlink to `/private/tmp` on macOS) resolved. A file that does not exist yet is resolved
/// through its parent, so the match never depends on the file still existing when the event is
/// handled (editors replace config files atomically).
fn canonical(path: &Path) -> PathBuf {
    if let Ok(resolved) = std::fs::canonicalize(path) {
        return resolved;
    }
    let name = path.file_name().unwrap_or_default();
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    std::fs::canonicalize(parent)
        .unwrap_or_else(|_| parent.to_path_buf())
        .join(name)
}

/// Whether `event` touches one of the `watched` files. The event path is canonicalised the
/// same way the watched files were in [`start`]: FSEvents reports real paths, while the config
/// may live under a symlinked directory. Creating a watched file's directory counts too: that
/// is what the nearest-existing-ancestor watch (see [`watch_directory`]) sees when a fresh
/// install's config directory appears.
fn event_touches(event: &Event, watched: &[PathBuf]) -> bool {
    event.paths.iter().any(|path| {
        let path = canonical(path);
        watched
            .iter()
            .any(|file| *file == path || file.parent() == Some(path.as_path()))
    })
}

/// The directory to watch for `file`: its parent when it exists, else the nearest existing
/// ancestor (a fresh install has no `~/.config/flaude` until the first Settings write).
fn watch_directory(file: &Path) -> PathBuf {
    let mut directory = file.parent().map(PathBuf::from).unwrap_or_default();
    while !directory.is_dir() {
        match directory.parent() {
            Some(parent) => directory = parent.to_path_buf(),
            None => break,
        }
    }
    directory
}

/// Watch `files`; `on_change` runs on the main thread after a debounced change.
pub fn start(files: Vec<PathBuf>, on_change: fn()) -> Option<FileWatcher> {
    start_files(files, on_change, &RELOAD_PENDING)
}

/// Like [`start`], with its own debounce flag, so one watcher's events never swallow
/// another's already-scheduled callback (the config reload's, say).
pub fn start_files(
    files: Vec<PathBuf>,
    on_change: fn(),
    pending: &'static AtomicBool,
) -> Option<FileWatcher> {
    let watched: Vec<PathBuf> = files.iter().map(|file| canonical(file)).collect();
    let mut directories: Vec<PathBuf> = watched.iter().map(|file| watch_directory(file)).collect();
    directories.sort();
    directories.dedup();
    let handler = move |result: notify::Result<Event>| {
        if let Ok(event) = result
            && event_touches(&event, &watched)
        {
            schedule_reload(on_change, pending);
        }
    };
    watch_directories(&directories, handler)
}

/// Watch everything that happens in `directory` (or, while it does not exist yet, in its
/// nearest existing ancestor): a new file, a changed one, the directory itself appearing.
/// `on_change` runs on the main thread after a debounce, `pending` being its own flag. This is
/// how the sub-agent viewer follows a transcript that may not exist yet (SPEC §3.18).
pub fn start_directory(
    directory: PathBuf,
    on_change: fn(),
    pending: &'static AtomicBool,
) -> Option<FileWatcher> {
    let wanted = canonical(&directory);
    let watched = watch_directory(&wanted);
    let handler = move |result: notify::Result<Event>| {
        if let Ok(event) = result
            && event_is_within(&event, &wanted)
        {
            schedule_reload(on_change, pending);
        }
    };
    watch_directories(&[watched], handler)
}

/// Whether `event` happened inside `directory`, or created one of its ancestors.
fn event_is_within(event: &Event, directory: &Path) -> bool {
    event.paths.iter().any(|path| {
        let path = canonical(path);
        path.starts_with(directory) || directory.starts_with(&path)
    })
}

/// Create the OS watcher for `directories` (each that exists) around `handler`.
fn watch_directories(
    directories: &[PathBuf],
    handler: impl notify::EventHandler,
) -> Option<FileWatcher> {
    let mut watcher = match notify::recommended_watcher(handler) {
        Ok(watcher) => watcher,
        Err(error) => {
            tracing::warn!("cannot create file watcher: {error}");
            return None;
        }
    };
    for directory in directories.iter().filter(|dir| dir.is_dir()) {
        if let Err(error) = watcher.watch(directory, RecursiveMode::NonRecursive) {
            tracing::warn!("cannot watch {}: {error}", directory.display());
        }
    }
    Some(FileWatcher { _watcher: watcher })
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::EventKind;
    use std::ffi::OsStr;

    #[test]
    fn events_are_filtered_by_file() {
        let watched = vec![PathBuf::from("/a/config"), PathBuf::from("/b/config.toml")];
        let hit = Event::new(EventKind::Any).add_path(PathBuf::from("/a/config"));
        let miss = Event::new(EventKind::Any).add_path(PathBuf::from("/a/other"));
        let wrong_dir = Event::new(EventKind::Any).add_path(PathBuf::from("/c/config"));
        assert!(event_touches(&hit, &watched));
        assert!(!event_touches(&miss, &watched));
        assert!(!event_touches(&wrong_dir, &watched));
        // the watched file's directory appearing (a fresh install) is a change
        let created = Event::new(EventKind::Any).add_path(PathBuf::from("/a"));
        assert!(event_touches(&created, &watched));
        let other_dir = Event::new(EventKind::Any).add_path(PathBuf::from("/c"));
        assert!(!event_touches(&other_dir, &watched));
    }

    #[test]
    fn a_missing_directory_watches_its_nearest_existing_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("existing")).unwrap();
        assert_eq!(
            watch_directory(&root.join("existing/config.toml")),
            root.join("existing")
        );
        assert_eq!(
            watch_directory(&root.join("missing/deeper/config.toml")),
            root
        );
        assert_eq!(watch_directory(&root.join("top.toml")), root);
    }

    #[test]
    fn symlinked_parents_match_their_canonical_events() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let config = link.join("config");
        std::fs::write(&config, "x").unwrap();
        // the watched file resolves through the symlinked directory
        let watched = vec![canonical(&config)];
        assert_eq!(watched[0], std::fs::canonicalize(&config).unwrap());
        // FSEvents reports the real path, which must match
        let hit = Event::new(EventKind::Any).add_path(real.join("config"));
        assert!(event_touches(&hit, &watched));
        // a sibling in the same real directory is still filtered out
        let other = Event::new(EventKind::Any).add_path(real.join("other"));
        assert!(!event_touches(&other, &watched));
        // a plain (non-symlinked) file resolves to itself
        let plain = dir.path().join("plain.toml");
        std::fs::write(&plain, "x").unwrap();
        let watched = vec![canonical(&plain)];
        let hit = Event::new(EventKind::Any).add_path(plain);
        assert!(event_touches(&hit, &watched));
    }

    #[test]
    fn missing_files_resolve_through_their_parent() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.toml");
        // the temp dir is under /var, a symlink to /private/var, on macOS
        assert_eq!(
            canonical(&missing),
            std::fs::canonicalize(dir.path())
                .unwrap()
                .join("missing.toml")
        );
        assert_eq!(
            canonical(&missing).file_name(),
            Some(OsStr::new("missing.toml"))
        );
    }

    #[test]
    fn a_directory_watch_sees_any_file_inside_and_the_directory_appearing() {
        let wanted = PathBuf::from("/s/subagents");
        let inside =
            Event::new(EventKind::Any).add_path(PathBuf::from("/s/subagents/agent-a1.jsonl"));
        let created = Event::new(EventKind::Any).add_path(PathBuf::from("/s"));
        let elsewhere = Event::new(EventKind::Any).add_path(PathBuf::from("/t/other.jsonl"));
        assert!(event_is_within(&inside, &wanted));
        assert!(event_is_within(&created, &wanted));
        assert!(!event_is_within(&elsewhere, &wanted));
    }
}
