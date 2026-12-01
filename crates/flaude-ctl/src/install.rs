//! Install / uninstall Flaude hook entries into Claude Code's JSON hooks config.
//!
//! Claude Code's `settings.json` uses the shape
//! `{"hooks": {"<Event>": [{"matcher"?: "...", "hooks": [{"type":"command","command":"..."}]}]}}`
//! verified against https://code.claude.com/docs/en/hooks (2026-11-23). Our entries are
//! identified by the exact command shape we generate (`hook_command`), never by a bare marker.
//! The file handling here (load, diff, backup, atomic write) is shared with the status-line
//! bridge (`statusline.rs`) through [`apply_edit`]; it never overwrites a backup, follows
//! symbolic links, re-checks the file before the rename and keeps the original mode.
//!
//! The Codex installer was removed on 2026-11-26 (owner decision: no Codex or Gemini
//! adapters, SPEC §1.2.7). `flaude-ctl hook codex <Event>` stays a no-op so a config that
//! still carries our entry keeps working (`hook::run`).

use crate::diff;
use serde_json::{Map, Value, json};
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MARKER: &str = "FLAUDE_CTL";

/// Upper bound on the `-2`, `-3`, … suffixes tried when backups of the same second pile up.
const MAX_BACKUP_TRIES: u32 = 1000;
/// Symbolic links followed before the path is refused (the kernel's own limit is lower).
const MAX_SYMLINK_HOPS: usize = 40;
/// How often the edit is redone when another program writes the file while we edit it.
const MAX_RETRIES: usize = 1;

/// The agent whose hooks are installed. Claude Code only: the Codex installer is gone
/// (SPEC §1.2.7), and the variant stays so the install code reads the same at every call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
        }
    }
    pub fn events(self) -> &'static [&'static str] {
        match self {
            Agent::Claude => &[
                "UserPromptSubmit",
                "PreToolUse",
                "PostToolUse",
                "Notification",
                "PermissionRequest",
                "Stop",
                "SubagentStart",
                "SubagentStop",
                "SessionStart",
                "SessionEnd",
                "StopFailure",
                "PostToolUseFailure",
            ],
        }
    }
    /// Default config path given explicit env values (no process-env access, for testability).
    pub fn default_path(
        self,
        home: Option<&Path>,
        config_dir_env: Option<&Path>,
    ) -> Result<PathBuf, String> {
        let base = |envdir: Option<&Path>, dot: &str| -> Result<PathBuf, String> {
            match envdir {
                Some(d) if !d.as_os_str().is_empty() => Ok(d.to_path_buf()),
                _ => Ok(home.ok_or("HOME is not set")?.join(dot)),
            }
        };
        match self {
            Agent::Claude => Ok(base(config_dir_env, ".claude")?.join("settings.json")),
        }
    }
}

pub fn hook_command(agent: Agent, event: &str) -> String {
    format!(
        "[ -n \"$FLAUDE_CTL\" ] && \"$FLAUDE_CTL\" hook {} {} || true",
        agent.name(),
        event
    )
}

/// The events of [`Agent::Claude`] that `root` has a Flaude entry for (`flaude-ctl doctor`).
pub fn installed_events(root: &Value) -> Vec<&'static str> {
    Agent::Claude
        .events()
        .iter()
        .copied()
        .filter(|event| has_our_entry(root, event))
        .collect()
}

/// Whether `root` holds one of our handlers under `event`.
fn has_our_entry(root: &Value, event: &str) -> bool {
    let groups = root
        .get("hooks")
        .and_then(|hooks| hooks.get(event))
        .and_then(Value::as_array);
    let handlers = groups
        .into_iter()
        .flatten()
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten();
    handlers.into_iter().any(is_ours)
}

/// Whether a handler is one we installed: its `command` must be exactly the shape
/// [`hook_command`] generates for one of our events. A user hook that merely mentions
/// `$FLAUDE_CTL` is not ours: it is never replaced and never removed on uninstall.
fn is_ours(handler: &Value) -> bool {
    let Some(command) = handler.get("command").and_then(Value::as_str) else {
        return false;
    };
    Agent::Claude
        .events()
        .iter()
        .any(|event| hook_command(Agent::Claude, event) == command)
}

fn our_handler(agent: Agent, event: &str) -> Value {
    json!({"type": "command", "command": hook_command(agent, event), "timeout": 5})
}

/// Make sure one event's group list contains exactly our current handler. Returns whether it changed.
fn ensure_event_entry(groups: &mut Vec<Value>, wanted: &Value) -> bool {
    let mut found = false;
    let mut changed = false;
    for handler in our_handlers_mut(groups) {
        found = true;
        if handler != wanted {
            *handler = wanted.clone();
            changed = true;
        }
    }
    if !found {
        groups.push(json!({"hooks": [wanted]}));
        changed = true;
    }
    changed
}

/// All handlers (across all groups) that carry our marker.
fn our_handlers_mut(groups: &mut [Value]) -> impl Iterator<Item = &mut Value> {
    groups
        .iter_mut()
        .filter_map(|group| group.get_mut("hooks").and_then(Value::as_array_mut))
        .flat_map(|handlers| handlers.iter_mut())
        .filter(|handler| is_ours(handler))
}

/// Merge our entries into `root`. Returns whether anything changed.
pub fn merge(root: &mut Value, agent: Agent) -> Result<bool, String> {
    let obj = root
        .as_object_mut()
        .ok_or("top-level JSON value is not an object")?;
    let hooks = obj
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    let hooks = hooks
        .as_object_mut()
        .ok_or("\"hooks\" exists but is not an object")?;
    let mut changed = false;
    for &event in agent.events() {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        let groups = groups
            .as_array_mut()
            .ok_or_else(|| format!("hooks.{event} exists but is not an array"))?;
        let wanted = our_handler(agent, event);
        changed |= ensure_event_entry(groups, &wanted);
    }
    Ok(changed)
}

/// Remove our handlers from one event's groups and drop the groups we emptied
/// (a group that was already empty is left alone). Returns how many handlers
/// were removed and how many groups were dropped.
fn remove_our_handlers(groups: &mut Vec<Value>) -> (usize, usize) {
    let mut removed_handlers = 0;
    let mut emptied_groups = Vec::new();
    for (index, group) in groups.iter_mut().enumerate() {
        let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            continue;
        };
        let before = handlers.len();
        handlers.retain(|handler| !is_ours(handler));
        if handlers.len() == before {
            continue;
        }
        removed_handlers += before - handlers.len();
        if handlers.is_empty() {
            emptied_groups.push(index);
        }
    }
    for &index in emptied_groups.iter().rev() {
        groups.remove(index);
    }
    (removed_handlers, emptied_groups.len())
}

/// Remove only our entries (and groups/arrays/objects that we emptied). Returns whether anything changed.
pub fn unmerge(root: &mut Value) -> Result<bool, String> {
    let obj = root
        .as_object_mut()
        .ok_or("top-level JSON value is not an object")?;
    let Some(hooks) = obj.get_mut("hooks") else {
        return Ok(false);
    };
    let hooks = hooks
        .as_object_mut()
        .ok_or("\"hooks\" exists but is not an object")?;
    let mut changed = false;
    let mut emptied_events = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let (removed, dropped_groups) = remove_our_handlers(groups);
        changed |= removed > 0;
        if dropped_groups > 0 && groups.is_empty() {
            emptied_events.push(event.clone());
        }
    }
    for event in emptied_events {
        hooks.shift_remove(&event);
    }
    if changed && hooks.is_empty() {
        obj.shift_remove("hooks");
    }
    Ok(changed)
}

pub fn render(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("serializable");
    s.push('\n');
    s
}

fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to do.
    Unchanged,
    /// Dry run: the diff that would be applied.
    DryRun(String),
    /// Written; path of the backup if the file pre-existed.
    Written { backup: Option<PathBuf> },
}

/// Current contents of a config file: its raw text (if it exists) and the parsed JSON.
struct LoadedConfig {
    text: Option<String>,
    root: Value,
    /// Taken just before the read and compared again just before the rename.
    stamp: Option<FileStamp>,
    /// The file's permission bits (0600 when the file is new).
    mode: u32,
}

fn empty_config(text: Option<String>, stamp: Option<FileStamp>, mode: u32) -> LoadedConfig {
    LoadedConfig {
        text,
        root: json!({}),
        stamp,
        mode,
    }
}

fn load_config(path: &Path) -> Result<LoadedConfig, String> {
    let stamp = file_stamp(path);
    let mode = file_mode(path);
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(empty_config(None, stamp, mode));
        }
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(empty_config(Some(text), stamp, mode));
    }
    let root: Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "{} is not valid JSON ({error}); refusing to modify it",
            path.display()
        )
    })?;
    Ok(LoadedConfig {
        text: Some(text),
        root,
        stamp,
        mode,
    })
}

fn dry_run_diff(path: &Path, old_text: Option<&str>, new_text: &str) -> String {
    let name = path.display().to_string();
    let old_name = if old_text.is_some() {
        name.clone()
    } else {
        "/dev/null".to_string()
    };
    diff::unified(old_text.unwrap_or(""), new_text, &old_name, &name)
}

/// Mode for a file we create next to `path`: the original's permission bits, or 0600 when
/// there is no original (a new `settings.json` may hold secrets and is never world-readable).
fn file_mode(path: &Path) -> u32 {
    fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o777)
        .unwrap_or(0o600)
}

/// `path`'s parent, or `.` when there is none.
fn parent_dir(path: &Path) -> PathBuf {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf()
}

/// `<name>.bak-<stamp>` for the first try, `<name>.bak-<stamp>-<n>` from the second on.
fn backup_name(base: &OsStr, stamp: &str, n: u32) -> OsString {
    let mut name = base.to_os_string();
    name.push(format!(".bak-{stamp}"));
    if n > 1 {
        name.push(format!("-{n}"));
    }
    name
}

/// Copy `text` (the bytes we read from `path`) to `<name>.bak-<timestamp>` next to it. An
/// existing backup is never overwritten: it is created with `create_new`, and when two
/// installs fall in the same second the second one gets a `-2` suffix (`-3`, … after that).
fn write_backup(text: &str, mode: u32, path: &Path, parent: &Path) -> Result<PathBuf, String> {
    write_backup_stamped(text, mode, path, parent, &timestamp())
}

fn write_backup_stamped(
    text: &str,
    mode: u32,
    path: &Path,
    parent: &Path,
    stamp: &str,
) -> Result<PathBuf, String> {
    let base = path.file_name().unwrap_or_default();
    for n in 1..=MAX_BACKUP_TRIES {
        let backup = parent.join(backup_name(base, stamp, n));
        match create_backup(text, mode, &backup) {
            Ok(()) => return Ok(backup),
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(format!("cannot write backup {}: {error}", backup.display()));
            }
            Err(_) => {}
        }
    }
    Err(format!(
        "cannot write a backup of {}: more than {MAX_BACKUP_TRIES} backups of the same second exist",
        path.display()
    ))
}

/// Write `text` into the new file `backup` with `mode`; a failed write leaves nothing behind.
fn create_backup(text: &str, mode: u32, backup: &Path) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(backup)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(backup);
        return Err(error);
    }
    Ok(())
}

/// Identity of a file's content between our read and our write: mtime and size. Claude Code
/// rewrites `settings.json` too; a different stamp means somebody else wrote in between.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

/// Unique temp path beside `path` (pid + nanoseconds, so two writers never share one).
fn temp_path(path: &Path, parent: &Path) -> PathBuf {
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    tmp_name.push(format!(".flaude-tmp-{}-{nanos}", std::process::id()));
    parent.join(tmp_name)
}

/// Write `text` to a temp file beside `path`, created with `mode` from its first byte,
/// then rename it into place. Returns `false` when `path` changed since it was read
/// (mtime or size): the temp file is removed and nothing is written.
fn write_temp_then_rename(
    tmp: &Path,
    path: &Path,
    text: &str,
    mode: u32,
    stamp: Option<FileStamp>,
) -> std::io::Result<bool> {
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    if file_stamp(path) != stamp {
        let _ = fs::remove_file(tmp);
        return Ok(false);
    }
    fs::rename(tmp, path)?;
    Ok(true)
}

/// Write `text` to a temp file beside `path`, then rename it into place. `Ok(false)` means
/// the file changed underneath us and nothing was written.
fn write_atomically(
    path: &Path,
    parent: &Path,
    text: &str,
    mode: u32,
    stamp: Option<FileStamp>,
) -> Result<bool, String> {
    let tmp = temp_path(path, parent);
    write_temp_then_rename(&tmp, path, text, mode, stamp).map_err(|error| {
        let _ = fs::remove_file(&tmp);
        format!("cannot write {}: {error}", path.display())
    })
}

/// The file `apply_edit` really edits. A symbolic link (dangling or not) is followed to
/// its target so the link survives and the target is written in place. A dangling link is
/// refused when its target's directory does not exist: a plain write would replace the
/// link with a regular file, and creating directories behind a link is not ours to do.
fn resolve_for_edit(path: &Path) -> Result<PathBuf, String> {
    let mut target = path.to_path_buf();
    for _ in 0..MAX_SYMLINK_HOPS {
        let Ok(meta) = fs::symlink_metadata(&target) else {
            return check_target_directory(path, &target);
        };
        if !meta.file_type().is_symlink() {
            return fs::canonicalize(&target)
                .map_err(|error| format!("cannot resolve {}: {error}", target.display()));
        }
        target = link_target(&target)?;
    }
    Err(format!(
        "{}: more than {MAX_SYMLINK_HOPS} symbolic links deep; refusing to edit it",
        path.display()
    ))
}

/// Where the symbolic link at `path` points, as an absolute path.
fn link_target(path: &Path) -> Result<PathBuf, String> {
    let link = fs::read_link(path)
        .map_err(|error| format!("cannot read the symbolic link {}: {error}", path.display()))?;
    Ok(if link.is_absolute() {
        link
    } else {
        parent_dir(path).join(link)
    })
}

/// `target` is missing. Without a link in the chain that is an ordinary new file; behind a
/// dangling link the target's directory must already exist.
fn check_target_directory(path: &Path, target: &Path) -> Result<PathBuf, String> {
    if path == target {
        return Ok(target.to_path_buf());
    }
    let parent = parent_dir(target);
    if !parent.is_dir() {
        return Err(format!(
            "{} is a symbolic link to {} but the directory {} does not exist; create it first (the link is left untouched)",
            path.display(),
            target.display(),
            parent.display()
        ));
    }
    Ok(target.to_path_buf())
}

/// Install (`install = true`) or uninstall our entries in `path`.
pub fn apply(path: &Path, agent: Agent, install: bool, dry_run: bool) -> Result<Outcome, String> {
    apply_edit(path, dry_run, |root| {
        if install {
            merge(root, agent)
        } else {
            unmerge(root)
        }
    })
}

/// Result of one write attempt.
enum Attempt {
    /// Renamed into place; `backup` is `None` when the file was new.
    Written(Option<PathBuf>),
    /// The file changed since it was read; nothing was written.
    Changed,
}

/// Back up the current file (when it exists) and rename the new text into place.
fn write_attempt(
    path: &Path,
    parent: &Path,
    new_text: &str,
    loaded: &LoadedConfig,
) -> Result<Attempt, String> {
    fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let backup = match &loaded.text {
        Some(text) => Some(write_backup(text, loaded.mode, path, parent)?),
        None => None,
    };
    if !write_atomically(path, parent, new_text, loaded.mode, loaded.stamp.clone())? {
        return Ok(Attempt::Changed);
    }
    Ok(Attempt::Written(backup))
}

fn changed_underneath(path: &Path) -> String {
    format!(
        "{} changed on disk while Flaude was editing it (another program wrote it); nothing was written. Run the command again.",
        path.display()
    )
}

/// Load the JSON config at `path`, let `edit` change its root, and write the result back
/// (a dry run only shows the diff). The safety rules are the same for hooks and for the
/// status-line bridge (SPEC §7.6.4, §3.11.3): invalid JSON is refused, a timestamped backup
/// precedes every write, the write is atomic, and an edit that changes nothing writes nothing.
///
/// Another program may write the file while we edit it (Claude Code rewrites
/// `settings.json`). Just before the rename the file's mtime and size are compared with
/// the values taken before our read; on a difference the file is re-read and `edit` is run
/// once more, and the write is refused when it changes again.
pub fn apply_edit(
    path: &Path,
    dry_run: bool,
    mut edit: impl FnMut(&mut Value) -> Result<bool, String>,
) -> Result<Outcome, String> {
    let path = resolve_for_edit(path)?;
    let parent = parent_dir(&path);
    let mut loaded = load_config(&path)?;
    let mut attempt = 0;
    loop {
        let changed = edit(&mut loaded.root)?;
        if !changed {
            return Ok(Outcome::Unchanged);
        }
        let new_text = render(&loaded.root);
        if dry_run {
            return Ok(Outcome::DryRun(dry_run_diff(
                &path,
                loaded.text.as_deref(),
                &new_text,
            )));
        }
        match write_attempt(&path, &parent, &new_text, &loaded)? {
            Attempt::Written(backup) => return Ok(Outcome::Written { backup }),
            Attempt::Changed if attempt == MAX_RETRIES => return Err(changed_underneath(&path)),
            Attempt::Changed => {}
        }
        attempt += 1;
        loaded = load_config(&path)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn installed(mut v: Value, agent: Agent) -> Value {
        assert!(merge(&mut v, agent).unwrap());
        v
    }

    #[test]
    fn command_shape() {
        assert_eq!(
            hook_command(Agent::Claude, "Stop"),
            r#"[ -n "$FLAUDE_CTL" ] && "$FLAUDE_CTL" hook claude Stop || true"#
        );
    }

    #[test]
    fn empty_object() {
        let v = installed(json!({}), Agent::Claude);
        let hooks = v["hooks"].as_object().unwrap();
        assert_eq!(hooks.len(), 12);
        assert!(hooks.contains_key("StopFailure") && hooks.contains_key("PostToolUseFailure"));
        // sub-agents (SPEC §3.9.2): both lifecycle events, no matcher so every type matches
        assert!(hooks.contains_key("SubagentStart") && hooks.contains_key("SubagentStop"));
        assert_eq!(
            v["hooks"]["SubagentStart"][0],
            json!({"hooks": [{"type": "command", "command": hook_command(Agent::Claude, "SubagentStart"), "timeout": 5}]})
        );
        assert_eq!(
            v["hooks"]["Stop"],
            json!([{"hooks": [{"type": "command", "command": hook_command(Agent::Claude, "Stop"), "timeout": 5}]}])
        );
        assert!(hooks.contains_key("PermissionRequest") && hooks.contains_key("SessionEnd"));
    }

    #[test]
    fn idempotent() {
        let mut v = installed(json!({"model": "x"}), Agent::Claude);
        let snapshot = v.clone();
        assert!(!merge(&mut v, Agent::Claude).unwrap());
        assert_eq!(v, snapshot);
    }

    #[test]
    fn preserves_unrelated_and_user_hooks() {
        let original = json!({
            "model": "opus",
            "permissions": {"allow": ["Bash(ls)"]},
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": "say done"}]}],
                "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "check.sh"}]}],
                "Custom": [1, 2]
            }
        });
        let v = installed(original.clone(), Agent::Claude);
        assert_eq!(v["model"], "opus");
        assert_eq!(v["permissions"], original["permissions"]);
        assert_eq!(v["hooks"]["Stop"][0], original["hooks"]["Stop"][0]);
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(
            v["hooks"]["PreToolUse"][0],
            original["hooks"]["PreToolUse"][0]
        );
        assert_eq!(v["hooks"]["Custom"], original["hooks"]["Custom"]);
        // uninstall restores exactly (value and key order)
        let mut u = v;
        assert!(unmerge(&mut u).unwrap());
        assert_eq!(u, original);
        assert_eq!(render(&u), render(&original));
    }

    #[test]
    fn uninstall_from_empty_restores_empty() {
        let mut v = installed(json!({}), Agent::Claude);
        assert!(unmerge(&mut v).unwrap());
        assert_eq!(v, json!({}));
        assert!(!unmerge(&mut v).unwrap());
    }

    #[test]
    fn uninstall_removes_only_our_handler_in_shared_group() {
        let mut v = json!({"hooks": {"Stop": [{"hooks": [
            {"type": "command", "command": "mine.sh"},
            {"type": "command", "command": hook_command(Agent::Claude, "Stop"), "timeout": 5}
        ]}]}});
        assert!(unmerge(&mut v).unwrap());
        assert_eq!(
            v,
            json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine.sh"}]}]}})
        );
    }

    #[test]
    fn user_hook_that_mentions_the_variable_is_not_ours() {
        let users_hook = [
            r#"[ -n "$FLAUDE_CTL" ] && old || true"#,
            "echo $FLAUDE_CTL",
            "\"$FLAUDE_CTL\" hook claude Stop",
        ];
        for command in users_hook {
            let original =
                json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": command}]}]}});
            let mut v = original.clone();
            assert!(merge(&mut v, Agent::Claude).unwrap());
            // the user's handler is kept as it was and ours is added in its own group
            assert_eq!(
                v["hooks"]["Stop"][0], original["hooks"]["Stop"][0],
                "{command}"
            );
            assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2, "{command}");
            assert!(unmerge(&mut v).unwrap());
            assert_eq!(v, original, "{command}");
        }
    }

    #[test]
    fn stale_entry_updated_in_place() {
        // an older install of ours: the exact command, but without the timeout field
        let mut v = json!({"hooks": {"Stop": [{"hooks": [
            {"type": "command", "command": hook_command(Agent::Claude, "Stop")}
        ]}]}});
        assert!(merge(&mut v, Agent::Claude).unwrap());
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(
            v["hooks"]["Stop"][0],
            json!({"hooks": [our_handler(Agent::Claude, "Stop")]})
        );
    }

    #[test]
    fn bad_shapes_error() {
        assert!(merge(&mut json!([]), Agent::Claude).is_err());
        assert!(merge(&mut json!({"hooks": []}), Agent::Claude).is_err());
        assert!(merge(&mut json!({"hooks": {"Stop": {}}}), Agent::Claude).is_err());
    }

    #[test]
    fn default_paths() {
        let h = Path::new("/h");
        assert_eq!(
            Agent::Claude.default_path(Some(h), None).unwrap(),
            Path::new("/h/.claude/settings.json")
        );
        assert_eq!(
            Agent::Claude
                .default_path(Some(h), Some(Path::new("/c")))
                .unwrap(),
            Path::new("/c/settings.json")
        );
        assert!(Agent::Claude.default_path(None, None).is_err());
    }

    #[test]
    fn timestamp_format() {
        let t = timestamp();
        assert_eq!(t.len(), 15);
        assert!(t.starts_with("20"));
    }

    fn write_settings(dir: &Path, text: &str) -> PathBuf {
        let path = dir.join("settings.json");
        fs::write(&path, text).unwrap();
        path
    }

    fn mode_of(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// Backup files of `dir` sorted by name, with their contents.
    fn backups_in(dir: &Path) -> Vec<(String, String)> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains(".bak-"))
            .collect();
        names.sort();
        names
            .iter()
            .map(|name| (name.clone(), fs::read_to_string(dir.join(name)).unwrap()))
            .collect()
    }

    /// The timestamp part of a backup name (`settings.json.bak-<stamp>` or `…-<n>`).
    fn stamp_of(name: &str) -> &str {
        &name["settings.json.bak-".len()..][..15]
    }

    fn has_temp_file(dir: &Path) -> bool {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|entry| entry.file_name().to_string_lossy().contains(".flaude-tmp-"))
    }

    fn add_status_line(path: &Path) {
        apply_edit(path, false, |root| {
            root["statusLine"] = json!({"type": "command", "command": "sl.sh"});
            Ok(true)
        })
        .unwrap();
    }

    const ORIGINAL: &str = "{\n  \"model\": \"opus\"\n}\n";

    #[test]
    fn backup_never_overwrites_an_existing_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_settings(dir.path(), "second");
        let stamp = "20261127-035100";
        // the bytes of a first read, then of a second read in the same second
        let one = write_backup_stamped("first", 0o600, &path, dir.path(), stamp).unwrap();
        let two = write_backup_stamped("second", 0o600, &path, dir.path(), stamp).unwrap();
        assert_eq!(
            one.file_name().unwrap(),
            "settings.json.bak-20261127-035100"
        );
        assert_eq!(
            two.file_name().unwrap(),
            "settings.json.bak-20261127-035100-2"
        );
        assert_eq!(fs::read_to_string(&one).unwrap(), "first");
        assert_eq!(fs::read_to_string(&two).unwrap(), "second");
    }

    #[test]
    fn two_installs_in_one_second_keep_both_backups() {
        for _ in 0..50 {
            let dir = tempfile::tempdir().unwrap();
            let path = write_settings(dir.path(), ORIGINAL);
            apply(&path, Agent::Claude, true, false).unwrap();
            let with_hooks = fs::read_to_string(&path).unwrap();
            // a second install in the same second (install-hooks && install-statusline)
            add_status_line(&path);
            let backups = backups_in(dir.path());
            let Some(second) = backups.get(1) else {
                panic!("only {} backup was kept: {backups:?}", backups.len());
            };
            if stamp_of(&backups[0].0) != stamp_of(&second.0) {
                continue;
            }
            assert_eq!(backups[0].1, ORIGINAL);
            assert_eq!(backups[1].1, with_hooks);
            assert_eq!(backups[1].0, format!("{}-2", backups[0].0));
            assert!(fs::read_to_string(&path).unwrap().contains("sl.sh"));
            return;
        }
        panic!("never observed two backups with the same timestamp");
    }

    #[test]
    fn new_and_existing_files_keep_a_private_mode() {
        let dir = tempfile::tempdir().unwrap();
        // a new settings.json is created 0600 from the start, never world-readable
        let fresh = dir.path().join("fresh").join("settings.json");
        apply(&fresh, Agent::Claude, true, false).unwrap();
        assert_eq!(mode_of(&fresh), 0o600);
        // an existing 0600 file: its replacement and the backup keep that mode
        let path = write_settings(dir.path(), ORIGINAL);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let outcome = apply(&path, Agent::Claude, true, false).unwrap();
        let Outcome::Written {
            backup: Some(backup),
        } = outcome
        else {
            panic!("expected a write with a backup");
        };
        assert_eq!(mode_of(&path), 0o600);
        assert_eq!(mode_of(&backup), 0o600);
    }

    #[test]
    fn dangling_symlink_is_written_through_and_survives() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = dir.path().join("settings.json");
        symlink("real/settings.json", &link).unwrap();
        apply(&link, Agent::Claude, true, false).unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let target = real.join("settings.json");
        assert!(fs::read_to_string(&target).unwrap().contains("FLAUDE_CTL"));
        // nothing to back up (the target did not exist) and no temp file left anywhere
        assert!(backups_in(&real).is_empty());
        assert!(!has_temp_file(dir.path()) && !has_temp_file(&real));
    }

    #[test]
    fn symlink_to_a_file_edits_the_target_and_keeps_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let target = write_settings(&real, ORIGINAL);
        let link = dir.path().join("settings.json");
        symlink(&target, &link).unwrap();
        apply(&link, Agent::Claude, true, false).unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let backups = backups_in(&real);
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].1, ORIGINAL);
        assert!(fs::read_to_string(&target).unwrap().contains("FLAUDE_CTL"));
    }

    #[test]
    fn dangling_symlink_into_a_missing_directory_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("settings.json");
        symlink("missing/settings.json", &link).unwrap();
        let error = apply(&link, Agent::Claude, true, false).unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(!dir.path().join("missing").exists());
    }

    #[test]
    fn a_concurrent_write_is_merged_in_and_both_versions_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_settings(dir.path(), ORIGINAL);
        let mut calls = 0;
        let outcome = apply_edit(&path, false, |root| {
            calls += 1;
            if calls == 1 {
                // Claude Code rewrites the file while we are editing it
                fs::write(&path, "{\n  \"model\": \"sonnet\"\n}\n").unwrap();
            }
            merge(root, Agent::Claude)
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert!(matches!(outcome, Outcome::Written { .. }));
        let written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["model"], "sonnet");
        assert!(written["hooks"]["Stop"].is_array());
        let backups = backups_in(dir.path());
        let kept: Vec<&str> = backups.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(kept, [ORIGINAL, "{\n  \"model\": \"sonnet\"\n}\n"]);
    }

    #[test]
    fn a_file_that_keeps_changing_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_settings(dir.path(), ORIGINAL);
        let mut calls = 0;
        let error = apply_edit(&path, false, |root| {
            calls += 1;
            fs::write(&path, format!("{{\n  \"model\": \"write {calls}\"\n}}\n")).unwrap();
            merge(root, Agent::Claude)
        })
        .unwrap_err();
        assert_eq!(calls, 2);
        assert!(
            error.contains("changed on disk") && error.contains("nothing was written"),
            "{error}"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"model\": \"write 2\"\n}\n"
        );
        assert!(!has_temp_file(dir.path()));
    }
}
