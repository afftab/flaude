//! The orchestrator instructions Flaude keeps in Claude Code's user `CLAUDE.md` (SPEC §3.19.9).
//!
//! Worker delegation only shows up in the sidebar when the orchestrating agent runs
//! `flaude-ctl spawn`; an agent that was never told about it starts its own background
//! processes instead. So the instructions live in one marked block, which this module adds,
//! updates and removes. Text outside the markers is never read into the result or changed,
//! the write is atomic (temp file, then rename), and a symbolic link is followed so the link
//! survives. The block is identified by its two marker lines only.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// First line of the block.
pub const BEGIN: &str = "<!-- flaude:orchestration:begin -->";
/// Last line of the block.
pub const END: &str = "<!-- flaude:orchestration:end -->";

/// File mode for a `CLAUDE.md` created from nothing.
const NEW_FILE_MODE: u32 = 0o644;

/// The text between the markers.
const BODY: &str = "## Delegating work to other agents (Flaude)

When you hand a task to another coding agent (a worker, a sub-agent run, a parallel job),
start it with `flaude-ctl spawn` so it opens in its own tab in the Flaude sidebar. Never
start workers with `nohup`, `&` or a background shell job: Flaude cannot see those.

```sh
flaude-ctl spawn <harness> \"<task, with every file path and acceptance check it needs>\"
```

- It prints `job <id> <folder>`. `<harness>` is a name from the `[workers]` table of
  `~/.config/flaude/config.toml`; `flaude-ctl jobs` lists the jobs.
- `flaude-ctl wait <id>` blocks and prints `<id> done|failed|lost <exit> <result path>`. It
  returns the instant the job ends. Run it as a background command (for example Bash with
  `run_in_background`) right after `spawn`, keep working, and you are woken when the job
  finishes: never sleep, poll, or sit idle. Several jobs: `wait <id> <id>` returns on the first.
  At its timeout it prints `<id> running`: start it again. Read the result file only when needed.
- `flaude-ctl kill <id>` ends a running job. `busy <n> running: <ids>` means the limit is
  full: `wait`, then `spawn` again.
- A task is plain text. Put the contents of a spec in it, or tell the worker which file to read.
- Outside Flaude (`flaude-ctl` not found) fall back to your own mechanism.";

/// The complete block, markers included, without a trailing newline.
pub fn block() -> String {
    format!("{BEGIN}\n{BODY}\n{END}")
}

/// What an install or removal did.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file already had exactly the wanted content.
    Unchanged,
    /// The file was written.
    Written,
}

/// Where the markers sit in `text`: byte offsets of the start of the begin line and the end
/// of the end line. `None` without a complete, correctly ordered pair.
fn find_block(text: &str) -> Option<(usize, usize)> {
    let begin = text.find(BEGIN)?;
    let end_marker = text[begin..].find(END)?;
    let end = begin + end_marker + END.len();
    Some((begin, end))
}

/// `text` with the block added (appended after a blank line) or replaced in place.
pub fn with_block(text: &str) -> String {
    let wanted = block();
    if let Some((begin, end)) = find_block(text) {
        return format!("{}{}{}", &text[..begin], wanted, &text[end..]);
    }
    if text.trim().is_empty() {
        return format!("{wanted}\n");
    }
    let separator = if text.ends_with('\n') { "\n" } else { "\n\n" };
    format!("{text}{separator}{wanted}\n")
}

/// `text` without the block and without the blank line that was added before it.
pub fn without_block(text: &str) -> String {
    let Some((begin, end)) = find_block(text) else {
        return text.to_string();
    };
    let before = text[..begin].trim_end_matches('\n');
    let after = text[end..].trim_start_matches('\n');
    if before.is_empty() {
        return after.to_string();
    }
    if after.is_empty() {
        return format!("{before}\n");
    }
    format!("{before}\n\n{after}")
}

/// The file an edit of `path` really writes: a symbolic link is followed to its target.
fn resolve(path: &Path) -> Result<PathBuf, String> {
    match fs::canonicalize(path) {
        Ok(real) => Ok(real),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(path.to_path_buf()),
        Err(error) => Err(format!("cannot resolve {}: {error}", path.display())),
    }
}

/// Read `path`; a missing file is empty text, a file that is not UTF-8 is refused untouched.
fn read_text(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

/// Write `text` beside `path` and rename it into place, keeping the old file's mode.
fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    let mode = match fs::metadata(path) {
        Ok(meta) => meta.permissions().mode() & 0o7777,
        Err(_) => NEW_FILE_MODE,
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".flaude-tmp-{}-{nanos}", std::process::id()));
    let tmp = path.with_file_name(name);
    let written = write_temp(&tmp, text, mode).and_then(|()| fs::rename(&tmp, path));
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {error}", path.display()));
    }
    Ok(())
}

fn write_temp(tmp: &Path, text: &str, mode: u32) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Add or update the block in the file at `path`. The file is created when its directory
/// exists; a missing directory is the caller's "Claude Code is not installed" case.
pub fn install(path: &Path) -> Result<Outcome, String> {
    let target = resolve(path)?;
    let old = read_text(&target)?;
    let new = with_block(&old);
    if new == old {
        return Ok(Outcome::Unchanged);
    }
    write_atomically(&target, &new)?;
    Ok(Outcome::Written)
}

/// Remove the block from the file at `path`; a file without one is left alone.
pub fn uninstall(path: &Path) -> Result<Outcome, String> {
    let target = resolve(path)?;
    let old = read_text(&target)?;
    let new = without_block(&old);
    if new == old {
        return Ok(Outcome::Unchanged);
    }
    write_atomically(&target, &new)?;
    Ok(Outcome::Written)
}

/// Whether the file at `path` carries the current block.
pub fn is_installed(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    text.contains(&block())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_appended_after_the_users_text_and_leaves_it_alone() {
        let mine = "# My rules\n\nBe brief.\n";
        let out = with_block(mine);
        assert!(out.starts_with(mine), "{out}");
        assert!(out.contains(BEGIN) && out.ends_with(&format!("{END}\n")));
    }

    #[test]
    fn adding_twice_equals_adding_once() {
        let once = with_block("rules");
        assert_eq!(with_block(&once), once);
    }

    #[test]
    fn a_stale_block_is_replaced_in_place() {
        let stale = format!("top\n\n{BEGIN}\nold text\n{END}\n\nbottom\n");
        let out = with_block(&stale);
        assert!(
            out.starts_with("top\n\n") && out.ends_with("\n\nbottom\n"),
            "{out}"
        );
        assert!(!out.contains("old text"));
        assert_eq!(out.matches(BEGIN).count(), 1);
    }

    #[test]
    fn removal_restores_the_original_text() {
        for original in ["", "rules\n", "rules", "a\n\nb\n"] {
            let installed = with_block(original);
            let restored = without_block(&installed);
            assert_eq!(restored.trim_end(), original.trim_end(), "{original:?}");
        }
    }

    #[test]
    fn a_begin_marker_without_an_end_is_not_a_block() {
        let broken = format!("rules\n{BEGIN}\nhalf a block\n");
        assert_eq!(without_block(&broken), broken);
        let out = with_block(&broken);
        assert!(out.starts_with(&broken), "the user's text is kept whole");
    }

    #[test]
    fn install_creates_updates_and_is_idempotent_and_keeps_the_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CLAUDE.md");
        assert_eq!(install(&path).unwrap(), Outcome::Written);
        assert!(is_installed(&path));
        assert_eq!(install(&path).unwrap(), Outcome::Unchanged);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&path, format!("mine\n\n{BEGIN}\nold\n{END}\n")).unwrap();
        assert_eq!(install(&path).unwrap(), Outcome::Written);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "a rewrite keeps the file's own mode");
    }

    #[test]
    fn a_symbolic_link_survives_and_its_target_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.md");
        fs::write(&real, "mine\n").unwrap();
        let link = dir.path().join("CLAUDE.md");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        install(&link).unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(fs::read_to_string(&real).unwrap().contains(BEGIN));
    }

    #[test]
    fn a_file_that_is_not_text_is_refused_and_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CLAUDE.md");
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(install(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), vec![0xff, 0xfe, 0x00]);
    }

    #[test]
    fn uninstall_removes_only_the_block() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CLAUDE.md");
        fs::write(&path, "mine\n").unwrap();
        install(&path).unwrap();
        uninstall(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine\n");
        assert_eq!(uninstall(&path).unwrap(), Outcome::Unchanged);
    }
}
