//! Window/tab state on disk (SPEC §8.1): `state.json` in the state directory.
//!
//! This module is pure data and file handling (no AppKit): the controller builds a [`State`]
//! snapshot, this module writes it atomically and reads it back, quarantining corrupt files.
//! The directory defaults to `~/Library/Application Support/Flaude` and can be redirected with
//! `FLAUDE_STATE_DIR` (tests and development never touch the real one).

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The only schema version this build understands.
pub const STATE_VERSION: u32 = 1;
const STATE_FILE: &str = "state.json";
/// Highest counter tried after the timestamp when a backup name is already taken.
const MAX_BACKUP_ATTEMPTS: u32 = 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// `[x, y, width, height]` in screen points.
    pub frame: Option<[f64; 4]>,
    pub sidebar_width: f64,
    pub sidebar_collapsed: bool,
    /// The `sidebar.width` setting that was in effect when `sidebar_width` was saved
    /// (SPEC §3.3.1). A saved width wins on relaunch only while the setting still has this
    /// value; editing the setting makes the new value win. Absent in older files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_width: Option<f64>,
}

impl Default for WindowState {
    fn default() -> Self {
        WindowState {
            frame: None,
            sidebar_width: crate::theme::SIDEBAR_WIDTH,
            sidebar_collapsed: false,
            config_width: None,
        }
    }
}

/// The sidebar width to start with (SPEC §3.3.1). The width the user dragged to wins while
/// the `sidebar.width` setting is unchanged since it was saved; when the setting changed,
/// the setting wins. A file from before the marker existed counts as unchanged while the
/// setting is still the default.
pub fn launch_sidebar_width(saved: &WindowState, config_width: f64) -> f64 {
    let unchanged = match saved.config_width {
        Some(at_save) => at_save == config_width,
        None => config_width == crate::theme::SIDEBAR_WIDTH,
    };
    if unchanged {
        saved.sidebar_width
    } else {
        config_width
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub id: String,
    pub custom_title: Option<String>,
    pub cwd: String,
    /// The tab this one was spawned under (SPEC §3.9.5); absent for a top-level tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// A bookmark for a directory (SPEC §3.17.1); omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// The directory a pinned tab returns to (SPEC §3.17.6); absent while unpinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_cwd: Option<String>,
    /// The palette slot chosen in **Color ▸** (SPEC §3.16.2); absent for Automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u8>,
}

/// `pinned` is written only when true (SPEC §3.17.6).
fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    #[serde(default)]
    pub window: WindowState,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    pub active_tab: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            version: STATE_VERSION,
            window: WindowState::default(),
            tabs: Vec::new(),
            active_tab: None,
        }
    }
}

/// A tab ready to be recreated with a fresh shell.
#[derive(Clone, Debug, PartialEq)]
pub struct RestoredTab {
    pub id: uuid::Uuid,
    pub custom_title: Option<String>,
    /// The directory the shell starts in: the wanted directory when it exists, else the
    /// fallback (SPEC §8.1.2).
    pub cwd: PathBuf,
    /// The bookmark a pinned tab keeps (SPEC §3.17.1, §3.17.6): the saved `pin_cwd`, else
    /// the saved `cwd`, even when that directory is missing. The shell falls back; the
    /// bookmark does not, and stays until the user pins again. `None` while unpinned.
    pub pin_cwd: Option<PathBuf>,
    pub active: bool,
    /// The parent to nest under, but only when that parent is restored as well (SPEC
    /// §3.9.5); `None` for a top-level tab.
    pub parent_id: Option<uuid::Uuid>,
    /// A bookmark for a directory (SPEC §3.17.1).
    pub pinned: bool,
    /// The palette slot chosen in **Color ▸** (SPEC §3.16.2).
    pub color: Option<u8>,
}

/// What a launch restores (SPEC §3.17.4, §3.17.5). Pure: the caller resolves directories
/// with [`Plan::restore`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The saved tabs to recreate, in their saved order.
    pub saved: Vec<SavedTab>,
    /// The id that should be active, when one of `saved` is.
    pub active: Option<String>,
    /// Open one fresh tab: a guest, a first run, or nothing survived the rules.
    pub fresh: bool,
}

/// Decide what this launch restores (SPEC §3.17.4, §3.17.5). A guest restores nothing; an
/// owner always restores its pinned tabs, and the unpinned ones only when `restore_tabs`
/// is on. The active tab is the saved one when it survived, else the first unpinned tab,
/// else the first tab. With nothing to restore the launch opens one fresh tab.
pub fn restore_plan(saved: Option<&State>, restore_tabs: bool, is_owner: bool) -> Plan {
    let Some(state) = saved.filter(|_| is_owner) else {
        return Plan::fresh();
    };
    let kept: Vec<SavedTab> = state
        .tabs
        .iter()
        .filter(|tab| tab.pinned || restore_tabs)
        .filter(|tab| uuid::Uuid::parse_str(&tab.id).is_ok())
        .cloned()
        .collect();
    if kept.is_empty() {
        return Plan::fresh();
    }
    let ids: Vec<&str> = kept.iter().map(|tab| tab.id.as_str()).collect();
    let active = state
        .active_tab
        .as_deref()
        .filter(|id| ids.contains(id))
        .map(str::to_string)
        .or_else(|| {
            kept.iter()
                .find(|tab| !tab.pinned)
                .map(|tab| tab.id.clone())
        })
        .or_else(|| kept.first().map(|tab| tab.id.clone()));
    Plan {
        saved: kept,
        active,
        fresh: false,
    }
}

impl Plan {
    /// A launch that opens one fresh tab and restores nothing.
    pub fn fresh() -> Plan {
        Plan {
            saved: Vec::new(),
            active: None,
            fresh: true,
        }
    }

    /// Turn the decision into tabs: directories are resolved (a missing one falls back to
    /// `fallback_cwd`, SPEC §8.1.2) and a tab nests only under a parent that survived. A
    /// pinned tab keeps its wanted directory as the bookmark even when the shell could not
    /// start there, so the next save does not replace it with the fallback. An id the file
    /// lists twice (a hand-edited or corrupt file) is restored once, from its first entry.
    pub fn restore(
        &self,
        fallback_cwd: &Path,
        dir_exists: impl Fn(&Path) -> bool,
    ) -> Vec<RestoredTab> {
        let restored: Vec<uuid::Uuid> = self
            .saved
            .iter()
            .filter_map(|saved| uuid::Uuid::parse_str(&saved.id).ok())
            .collect();
        let mut seen: Vec<uuid::Uuid> = Vec::new();
        let mut tabs: Vec<RestoredTab> = self
            .saved
            .iter()
            .filter_map(|saved| {
                let id = uuid::Uuid::parse_str(&saved.id).ok()?;
                if seen.contains(&id) {
                    return None;
                }
                seen.push(id);
                // A pinned tab returns to its bookmark, not to wherever it was left.
                let wanted = saved.pin_cwd.clone().unwrap_or_else(|| saved.cwd.clone());
                let wanted = PathBuf::from(wanted);
                let cwd = if dir_exists(&wanted) {
                    wanted.clone()
                } else {
                    fallback_cwd.to_path_buf()
                };
                let parent_id = saved
                    .parent_id
                    .as_deref()
                    .and_then(|parent| uuid::Uuid::parse_str(parent).ok())
                    .filter(|parent| restored.contains(parent));
                Some(RestoredTab {
                    id,
                    custom_title: saved.custom_title.clone(),
                    cwd,
                    pin_cwd: saved.pinned.then_some(wanted),
                    active: self.active.as_deref() == Some(saved.id.as_str()),
                    parent_id,
                    pinned: saved.pinned,
                    color: saved.color,
                })
            })
            .collect();
        if !tabs.is_empty() && !tabs.iter().any(|tab| tab.active) {
            tabs[0].active = true;
        }
        tabs
    }
}

#[cfg(test)]
impl State {
    /// Tabs to recreate when an owner restores everything: the plan of
    /// [`restore_plan`] with `restore_tabs` on, resolved.
    pub fn restored_tabs(
        &self,
        fallback_cwd: &Path,
        dir_exists: impl Fn(&Path) -> bool,
    ) -> Vec<RestoredTab> {
        restore_plan(Some(self), true, true).restore(fallback_cwd, dir_exists)
    }
}

/// The state directory: `FLAUDE_STATE_DIR`, else `~/Library/Application Support/Flaude`.
pub fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("FLAUDE_STATE_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join("Library/Application Support/Flaude")
}

/// Result of reading the state file.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// No state file yet.
    Missing,
    Restored(State),
    /// The file was unreadable or from an unknown version; it was moved to `backup`.
    Quarantined {
        backup: Option<PathBuf>,
    },
}

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// Move the unreadable state file aside under `state.json.bak-<ts>`. A name that is
/// already taken gets `-2`, `-3`, ... appended: an earlier quarantine (same second) is
/// never overwritten.
fn quarantine(path: &Path) -> Option<PathBuf> {
    quarantine_stamped(path, timestamp())
}

fn quarantine_stamped(path: &Path, stamp: u64) -> Option<PathBuf> {
    let backup = free_backup_path(path, stamp)?;
    match std::fs::rename(path, &backup) {
        Ok(()) => Some(backup),
        Err(error) => {
            tracing::warn!("could not back up corrupt state file: {error}");
            let _ = std::fs::remove_file(&backup);
            None
        }
    }
}

/// Reserve a backup name next to `path` with `create_new`, so two writers in the same
/// second never pick the same file. The empty placeholder is renamed over afterwards.
fn free_backup_path(path: &Path, stamp: u64) -> Option<PathBuf> {
    for attempt in 1..=MAX_BACKUP_ATTEMPTS {
        let name = if attempt == 1 {
            format!("{STATE_FILE}.bak-{stamp}")
        } else {
            format!("{STATE_FILE}.bak-{stamp}-{attempt}")
        };
        let candidate = path.with_file_name(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(_) => return Some(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                tracing::warn!("could not reserve {}: {error}", candidate.display());
                return None;
            }
        }
    }
    tracing::warn!(
        "no free backup name for {} below {MAX_BACKUP_ATTEMPTS} tries",
        path.display()
    );
    None
}

/// Read `dir/state.json`. Corrupt or unknown-version files are backed up (SPEC §8.1.3).
pub fn load_from(dir: &Path) -> Loaded {
    let path = dir.join(STATE_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(error) => {
            tracing::warn!("cannot read {}: {error}", path.display());
            return Loaded::Quarantined {
                backup: quarantine(&path),
            };
        }
    };
    match serde_json::from_str::<State>(&text) {
        Ok(state) if state.version == STATE_VERSION => Loaded::Restored(state),
        Ok(state) => {
            tracing::warn!("unknown state version {}", state.version);
            Loaded::Quarantined {
                backup: quarantine(&path),
            }
        }
        Err(error) => {
            tracing::warn!("corrupt state file: {error}");
            Loaded::Quarantined {
                backup: quarantine(&path),
            }
        }
    }
}

/// Write `state` atomically: a private (0600) temp file in the same directory, then rename
/// (SPEC §8.1.1). The temp name is unique per write, so two instances saving at once do
/// not clobber each other's temp file, and it is removed whenever a step fails.
pub fn save_to(dir: &Path, state: &State) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_vec_pretty(state)?;
    let temp = dir.join(temp_file_name());
    let written =
        write_temp(&temp, &json).and_then(|()| std::fs::rename(&temp, dir.join(STATE_FILE)));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// `state.json.<pid>.<counter>.tmp`: unique within a process and across processes.
fn temp_file_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{STATE_FILE}.{}.{}.tmp", std::process::id(), sequence)
}

fn write_temp(temp: &Path, json: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(temp)?;
    file.write_all(json)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dragged(width: f64, config_at_save: Option<f64>) -> WindowState {
        WindowState {
            sidebar_width: width,
            config_width: config_at_save,
            ..WindowState::default()
        }
    }

    #[test]
    fn a_dragged_width_wins_while_the_setting_is_unchanged() {
        assert_eq!(
            launch_sidebar_width(&dragged(280.0, Some(232.0)), 232.0),
            280.0
        );
        assert_eq!(
            launch_sidebar_width(&dragged(280.0, Some(260.0)), 260.0),
            280.0
        );
    }

    #[test]
    fn an_edited_setting_wins_over_the_saved_width() {
        assert_eq!(
            launch_sidebar_width(&dragged(280.0, Some(232.0)), 300.0),
            300.0
        );
    }

    #[test]
    fn an_old_file_keeps_its_width_only_under_the_default_setting() {
        assert_eq!(
            launch_sidebar_width(&dragged(280.0, None), crate::theme::SIDEBAR_WIDTH),
            280.0
        );
        assert_eq!(launch_sidebar_width(&dragged(280.0, None), 300.0), 300.0);
    }

    #[test]
    fn the_config_width_marker_round_trips_and_old_files_still_load() {
        let state = sample();
        let text = serde_json::to_string(&state).unwrap();
        let back: State = serde_json::from_str(&text).unwrap();
        assert_eq!(back.window.config_width, Some(232.0));
        let old = text.replace(",\"config_width\":232.0", "");
        let loaded: State = serde_json::from_str(&old).unwrap();
        assert_eq!(loaded.window.config_width, None);
    }

    fn sample() -> State {
        State {
            version: STATE_VERSION,
            window: WindowState {
                frame: Some([10.0, 20.0, 1100.0, 720.0]),
                sidebar_width: 240.0,
                sidebar_collapsed: true,
                config_width: Some(232.0),
            },
            tabs: vec![
                SavedTab {
                    id: "11111111-1111-4111-8111-111111111111".into(),
                    custom_title: Some("api".into()),
                    cwd: "/tmp".into(),
                    parent_id: None,
                    pinned: false,
                    pin_cwd: None,
                    color: None,
                },
                SavedTab {
                    id: "22222222-2222-4222-8222-222222222222".into(),
                    custom_title: None,
                    cwd: "/definitely/missing".into(),
                    parent_id: Some("11111111-1111-4111-8111-111111111111".into()),
                    pinned: false,
                    pin_cwd: None,
                    color: None,
                },
            ],
            active_tab: Some("22222222-2222-4222-8222-222222222222".into()),
        }
    }

    /// A temp directory that removes itself when the test ends, pass or fail, so the
    /// suite leaves no `flaude-test-*` directories behind.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> TestDir {
            let dir =
                std::env::temp_dir().join(format!("flaude-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            TestDir(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl std::ops::Deref for TestDir {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TestDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    fn temp_dir(name: &str) -> TestDir {
        TestDir::new(name)
    }

    #[test]
    fn round_trip_through_disk() {
        let dir = temp_dir("roundtrip");
        save_to(&dir, &sample()).unwrap();
        assert_eq!(load_from(&dir), Loaded::Restored(sample()));
        assert_eq!(
            entries(&dir),
            vec!["state.json"],
            "no temp file left behind"
        );
    }

    /// Save a sample whose first tab carries `writer-<index>` as its custom title.
    fn save_titled(dir: &Path, index: usize) {
        let mut state = sample();
        state.active_tab = None;
        state.tabs[0].custom_title = Some(format!("writer-{index}"));
        save_to(dir, &state).unwrap();
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn saved_state_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("private");
        save_to(&dir, &sample()).unwrap();
        let mode = std::fs::metadata(dir.join(STATE_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "state.json must not be world readable");
    }

    #[test]
    fn a_failed_rename_removes_the_temp_file() {
        let dir = temp_dir("failed-rename");
        std::fs::create_dir_all(dir.join(STATE_FILE)).unwrap();
        assert!(
            save_to(&dir, &sample()).is_err(),
            "renaming onto a directory fails"
        );
        assert_eq!(entries(&dir), vec!["state.json"], "no stray temp file");
    }

    #[test]
    fn concurrent_saves_use_distinct_temp_files() {
        let dir = temp_dir("concurrent");
        let writers: Vec<_> = (0..8)
            .map(|index| {
                let dir = dir.to_path_buf();
                std::thread::spawn(move || save_titled(&dir, index))
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        assert!(matches!(load_from(&dir), Loaded::Restored(_)));
        assert_eq!(entries(&dir), vec!["state.json"], "no stray temp file");
    }

    #[test]
    fn two_quarantines_in_the_same_second_keep_both_backups() {
        let dir = temp_dir("two-quarantines");
        std::fs::create_dir_all(&dir).unwrap();
        let first = b"{ first";
        let second = b"{ second";
        std::fs::write(dir.join(STATE_FILE), first).unwrap();
        let one = quarantine_stamped(&dir.join(STATE_FILE), 1_700_000_000).unwrap();
        std::fs::write(dir.join(STATE_FILE), second).unwrap();
        let two = quarantine_stamped(&dir.join(STATE_FILE), 1_700_000_000).unwrap();
        assert_ne!(one, two, "the second backup must not reuse the first name");
        assert_eq!(std::fs::read(&one).unwrap(), first);
        assert_eq!(std::fs::read(&two).unwrap(), second);
        assert_eq!(
            entries(&dir),
            vec!["state.json.bak-1700000000", "state.json.bak-1700000000-2"]
        );
    }

    #[test]
    fn missing_file_is_reported() {
        let dir = temp_dir("missing");
        assert_eq!(load_from(&dir), Loaded::Missing);
    }

    #[test]
    fn corrupt_file_is_backed_up_and_removed() {
        let dir = temp_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(STATE_FILE), "{ not json").unwrap();
        let Loaded::Quarantined { backup } = load_from(&dir) else {
            panic!("expected quarantine");
        };
        let backup = backup.expect("backup path");
        assert!(backup.exists());
        assert!(!dir.join(STATE_FILE).exists());
        assert_eq!(load_from(&dir), Loaded::Missing);
    }

    #[test]
    fn unknown_version_is_quarantined() {
        let dir = temp_dir("version");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(STATE_FILE),
            r#"{"version": 99, "tabs": [], "active_tab": null}"#,
        )
        .unwrap();
        assert!(matches!(load_from(&dir), Loaded::Quarantined { .. }));
    }

    #[test]
    fn missing_cwd_falls_back_and_active_is_kept() {
        let tabs = sample().restored_tabs(Path::new("/home/me"), |path| path == Path::new("/tmp"));
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].cwd, PathBuf::from("/tmp"));
        assert_eq!(tabs[0].custom_title.as_deref(), Some("api"));
        assert_eq!(tabs[1].cwd, PathBuf::from("/home/me"));
        assert!(tabs[1].active && !tabs[0].active);
    }

    #[test]
    fn missing_active_tab_defaults_to_first() {
        let mut state = sample();
        state.active_tab = Some("33333333-3333-4333-8333-333333333333".into());
        let tabs = state.restored_tabs(Path::new("/"), |_| true);
        assert!(tabs[0].active);
        assert!(!tabs[1].active);
    }

    #[test]
    fn bad_ids_are_dropped() {
        let mut state = sample();
        state.tabs[0].id = "not-a-uuid".into();
        let tabs = state.restored_tabs(Path::new("/"), |_| true);
        assert_eq!(tabs.len(), 1);
    }

    #[test]
    fn an_id_listed_twice_is_restored_once() {
        // a hand-edited or corrupt file repeats A: the first entry wins, nothing else moves
        let mut again = saved(A, false);
        again.custom_title = Some("the duplicate".into());
        again.cwd = "/elsewhere".into();
        let state = state_with(
            vec![saved(A, false), saved(B, false), again.clone()],
            Some(B),
        );
        let tabs = state.restored_tabs(Path::new("/"), |_| true);
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].id, uuid::Uuid::parse_str(A).unwrap());
        assert_eq!(tabs[0].custom_title, None);
        assert_eq!(tabs[0].cwd, PathBuf::from("/tmp"));
        assert_eq!(tabs[0].parent_id, None);
        assert!(tabs[1].active);
        // a duplicate that is the saved active tab activates the first entry
        let state = state_with(vec![saved(A, false), again], Some(A));
        let tabs = state.restored_tabs(Path::new("/"), |_| true);
        assert_eq!(tabs.len(), 1);
        assert!(tabs[0].active);
    }

    #[test]
    fn parent_id_round_trips_and_needs_a_restored_parent() {
        let dir = temp_dir("parent");
        save_to(&dir, &sample()).unwrap();
        let Loaded::Restored(state) = load_from(&dir) else {
            panic!("expected a restored state");
        };
        assert_eq!(
            state.tabs[1].parent_id.as_deref(),
            Some(sample().tabs[0].id.as_str())
        );
        let tabs = state.restored_tabs(Path::new("/"), |_| true);
        let parent = uuid::Uuid::parse_str(sample().tabs[0].id.as_str()).unwrap();
        assert_eq!(tabs[1].parent_id, Some(parent));
        // a parent that was not restored leaves the tab top level
        let mut orphan = sample();
        orphan.tabs[1].parent_id = Some("33333333-3333-4333-8333-333333333333".into());
        let tabs = orphan.restored_tabs(Path::new("/"), |_| true);
        assert_eq!(tabs[1].parent_id, None);
        // a parent that is dropped for a bad id counts as not restored
        let mut bad = sample();
        bad.tabs[0].id = "not-a-uuid".into();
        let tabs = bad.restored_tabs(Path::new("/"), |_| true);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].parent_id, None);
    }

    fn saved(id: &str, pinned: bool) -> SavedTab {
        SavedTab {
            id: id.into(),
            custom_title: None,
            cwd: "/tmp".into(),
            parent_id: None,
            pinned,
            pin_cwd: pinned.then(|| "/tmp".to_string()),
            color: None,
        }
    }

    fn state_with(tabs: Vec<SavedTab>, active: Option<&str>) -> State {
        State {
            version: STATE_VERSION,
            window: WindowState::default(),
            tabs,
            active_tab: active.map(str::to_string),
        }
    }

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const C: &str = "33333333-3333-4333-8333-333333333333";

    #[test]
    fn a_guest_restores_nothing() {
        let state = state_with(vec![saved(A, true), saved(B, false)], Some(B));
        let plan = restore_plan(Some(&state), true, false);
        assert_eq!(plan, Plan::fresh());
        // ... even with restore_tabs off, and even with no saved state
        assert_eq!(restore_plan(Some(&state), false, false), Plan::fresh());
        assert_eq!(restore_plan(None, true, false), Plan::fresh());
    }

    #[test]
    fn an_owner_restores_everything_when_restore_tabs_is_on() {
        let state = state_with(vec![saved(A, true), saved(B, false)], Some(B));
        let plan = restore_plan(Some(&state), true, true);
        assert!(!plan.fresh);
        assert_eq!(plan.saved.len(), 2);
        assert_eq!(plan.active.as_deref(), Some(B));
    }

    #[test]
    fn restore_tabs_off_keeps_only_the_pinned_tabs() {
        let state = state_with(
            vec![saved(A, true), saved(B, false), saved(C, true)],
            Some(B),
        );
        let plan = restore_plan(Some(&state), false, true);
        assert_eq!(plan.saved.len(), 2);
        assert!(plan.saved.iter().all(|tab| tab.pinned));
        // the saved active tab was dropped: the first unpinned restored tab, else the first
        assert_eq!(plan.active.as_deref(), Some(A));
    }

    #[test]
    fn restore_tabs_off_with_no_pinned_tabs_opens_a_fresh_tab() {
        let state = state_with(vec![saved(A, false), saved(B, false)], Some(A));
        let plan = restore_plan(Some(&state), false, true);
        assert_eq!(plan, Plan::fresh());
        // an empty state and a missing one both open a fresh tab
        assert_eq!(
            restore_plan(Some(&State::default()), true, true),
            Plan::fresh()
        );
        assert_eq!(restore_plan(None, true, true), Plan::fresh());
    }

    #[test]
    fn a_missing_active_tab_falls_back_to_the_first_unpinned_tab() {
        let state = state_with(vec![saved(A, true), saved(B, false)], Some("nope"));
        let plan = restore_plan(Some(&state), true, true);
        assert_eq!(plan.active.as_deref(), Some(B));
        // with only pinned tabs the first of them is active
        let pinned_only = state_with(vec![saved(A, true), saved(C, true)], Some("nope"));
        let plan = restore_plan(Some(&pinned_only), false, true);
        assert_eq!(plan.active.as_deref(), Some(A));
    }

    #[test]
    fn a_pinned_tab_returns_to_its_bookmark_not_its_last_directory() {
        let mut tab = saved(A, true);
        tab.cwd = "/gone".into();
        tab.pin_cwd = Some("/tmp".into());
        let state = state_with(vec![tab], Some(A));
        let tabs = restore_plan(Some(&state), false, true)
            .restore(Path::new("/home"), |path| path == Path::new("/tmp"));
        assert_eq!(tabs.len(), 1);
        assert!(tabs[0].pinned);
        assert_eq!(tabs[0].cwd, PathBuf::from("/tmp"));
        // an available bookmark is carried as it was
        assert_eq!(tabs[0].pin_cwd.as_deref(), Some(Path::new("/tmp")));
    }

    #[test]
    fn a_missing_pin_cwd_falls_back_to_the_saved_directory_then_home() {
        let mut tab = saved(A, true);
        tab.pin_cwd = None;
        tab.cwd = "/tmp".into();
        let state = state_with(vec![tab], Some(A));
        let tabs = restore_plan(Some(&state), true, true)
            .restore(Path::new("/home"), |path| path == Path::new("/tmp"));
        assert_eq!(tabs[0].cwd, PathBuf::from("/tmp"));
        // ... and a missing directory falls back to $HOME
        let mut tab = saved(A, true);
        tab.pin_cwd = Some("/definitely/missing".into());
        let state = state_with(vec![tab], Some(A));
        let tabs = restore_plan(Some(&state), true, true).restore(Path::new("/home"), |_| false);
        assert_eq!(tabs[0].cwd, PathBuf::from("/home"));
    }

    #[test]
    fn a_missing_bookmark_keeps_the_pin_and_starts_in_the_fallback() {
        // An unmounted volume: the shell cannot start there, but the bookmark survives so
        // the next save does not replace it with the fallback directory.
        let mut tab = saved(A, true);
        tab.pin_cwd = Some("/Volumes/gone/code".into());
        tab.cwd = "/Volumes/gone/code".into();
        let state = state_with(vec![tab], Some(A));
        let tabs = restore_plan(Some(&state), false, true).restore(Path::new("/home"), |_| false);
        assert_eq!(tabs.len(), 1);
        assert!(tabs[0].pinned);
        assert_eq!(tabs[0].cwd, PathBuf::from("/home"));
        assert_eq!(
            tabs[0].pin_cwd.as_deref(),
            Some(Path::new("/Volumes/gone/code")),
            "the bookmark is the wanted directory, not the fallback"
        );
    }

    #[test]
    fn an_old_pinned_tab_without_a_bookmark_keeps_its_saved_directory() {
        // `pinned: true` with no `pin_cwd` (an old file): the saved cwd is the bookmark.
        let mut tab = saved(A, true);
        tab.pin_cwd = None;
        tab.cwd = "/gone".into();
        let state = state_with(vec![tab], Some(A));
        let tabs = restore_plan(Some(&state), true, true).restore(Path::new("/home"), |_| false);
        assert_eq!(tabs[0].cwd, PathBuf::from("/home"));
        assert_eq!(tabs[0].pin_cwd.as_deref(), Some(Path::new("/gone")));
    }

    #[test]
    fn an_unpinned_tab_has_no_bookmark_even_when_its_directory_is_missing() {
        let mut tab = saved(B, false);
        tab.cwd = "/gone".into();
        let state = state_with(vec![tab], Some(B));
        let tabs = restore_plan(Some(&state), true, true).restore(Path::new("/home"), |_| false);
        assert!(!tabs[0].pinned);
        assert_eq!(tabs[0].cwd, PathBuf::from("/home"));
        assert_eq!(tabs[0].pin_cwd, None);
    }

    #[test]
    fn colors_survive_the_plan_and_the_parent_rule_is_unchanged() {
        let mut parent = saved(A, false);
        parent.color = Some(5);
        let mut child = saved(B, false);
        child.parent_id = Some(A.into());
        let state = state_with(vec![parent, child], Some(B));
        let tabs = restore_plan(Some(&state), true, true).restore(Path::new("/"), |_| true);
        assert_eq!(tabs[0].color, Some(5));
        assert_eq!(tabs[1].parent_id, Some(uuid::Uuid::parse_str(A).unwrap()));
        // restore_tabs off drops the unpinned parent, so the child is dropped with it
        let plan = restore_plan(Some(&state), false, true);
        assert_eq!(plan, Plan::fresh());
    }

    #[test]
    fn the_plan_round_trips_pinned_tabs_through_disk() {
        let dir = temp_dir("pinned");
        let mut state = state_with(vec![saved(A, true)], Some(A));
        state.tabs[0].pin_cwd = Some("/tmp/code".into());
        state.tabs[0].color = Some(3);
        save_to(&dir, &state).unwrap();
        let Loaded::Restored(loaded) = load_from(&dir) else {
            panic!("expected a restored state");
        };
        assert!(loaded.tabs[0].pinned);
        assert_eq!(loaded.tabs[0].pin_cwd.as_deref(), Some("/tmp/code"));
        assert_eq!(loaded.tabs[0].color, Some(3));
        // `pinned: false` and absent optional fields are not written
        let text = std::fs::read_to_string(dir.join(STATE_FILE)).unwrap();
        assert!(text.contains("\"pinned\": true"), "{text}");
        let mut plain = state_with(vec![saved(B, false)], None);
        plain.tabs[0].color = None;
        save_to(&dir, &plain).unwrap();
        let text = std::fs::read_to_string(dir.join(STATE_FILE)).unwrap();
        assert!(!text.contains("pinned"), "{text}");
        assert!(!text.contains("pin_cwd"), "{text}");
        assert!(!text.contains("color"), "{text}");
    }

    #[test]
    fn old_files_without_parent_id_still_load() {
        let dir = temp_dir("old");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(STATE_FILE),
            r#"{"version":1,"tabs":[{"id":"11111111-1111-4111-8111-111111111111","cwd":"/tmp","custom_title":null},{"id":"22222222-2222-4222-8222-222222222222","cwd":"/tmp"}],"active_tab":null}"#,
        )
        .unwrap();
        let Loaded::Restored(state) = load_from(&dir) else {
            panic!("expected a restored state");
        };
        assert_eq!(state.tabs.len(), 2);
        assert!(state.tabs.iter().all(|tab| tab.parent_id.is_none()));
        // and the file written back does not grow a parent_id field
        save_to(&dir, &state).unwrap();
        let text = std::fs::read_to_string(dir.join(STATE_FILE)).unwrap();
        assert!(!text.contains("parent_id"), "{text}");
    }
}
