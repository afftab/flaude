//! First-run defaults for the `[workers]` table (SPEC §3.19.2, §3.19.11).
//!
//! `flaude-ctl spawn` accepts only harness names from `[workers]`, so a fresh install would
//! refuse every delegation until the user wrote a line per tool. On the first launch that
//! finds one of the known coding-agent CLIs on `PATH`, a line for it is added to
//! `config.toml` (comments and every other key untouched, atomic write). It happens once:
//! a marker file in the state directory records it, so a line the user later edits or
//! deletes is never put back, and a key the user already set is never overwritten.
//!
//! The templates are headless modes checked against each tool's `--help`, and none of them
//! bypasses a permission check: an unattended worker may edit files in its working directory
//! (`acceptEdits`, `workspace-write`, `auto_edit`) but is not given blanket shell access.
//! The orchestrator still can only name a harness; it never supplies a command.

use crate::config_edit::{self, Edit, Value};
use std::path::{Path, PathBuf};

/// One known harness: the table key, the executable to look for, and the command template.
struct Known {
    name: &'static str,
    executable: &'static str,
    template: &'static str,
}

/// The seed table. `{prompt}` becomes `"$FLAUDE_TASK"` (SPEC §3.19.2).
const KNOWN: &[Known] = &[
    Known {
        name: "claude",
        executable: "claude",
        template: "claude -p --permission-mode acceptEdits {prompt}",
    },
    Known {
        name: "codex",
        executable: "codex",
        template: "codex exec --sandbox workspace-write {prompt}",
    },
    Known {
        name: "opencode",
        executable: "opencode",
        template: "opencode run {prompt}",
    },
    Known {
        name: "gemini",
        executable: "gemini",
        template: "gemini --approval-mode auto_edit -p {prompt}",
    },
    Known {
        name: "prime-agent",
        executable: "prime-agent",
        template: "prime-agent -p --mode json --cwd \"$PWD\" {prompt}",
    },
];

/// Directories (relative to `$HOME`) where these CLIs usually install themselves.
const HOME_BIN_DIRS: &[&str] = &[".local/bin", ".cargo/bin", ".bun/bin", ".npm-global/bin"];

/// System directories outside the minimal `PATH` a Finder or Dock launch gets.
const SYSTEM_BIN_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];

/// The directories to search: the process `PATH` first, then the usual install locations.
/// An app started from Finder or the Dock does not inherit the shell's `PATH`, so without
/// the extra directories none of these tools would be found there.
pub fn search_path(path: Option<std::ffi::OsString>, home: Option<&Path>) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = path
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    for dir in SYSTEM_BIN_DIRS {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(home) = home {
        for dir in HOME_BIN_DIRS {
            dirs.push(home.join(dir));
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Name of the marker file in the state directory.
const MARKER: &str = "workers-seeded";

/// What a launch-time seeding did.
#[derive(Debug, PartialEq, Eq)]
pub enum Seeded {
    /// `general.install_hooks` is off.
    Disabled,
    /// An earlier launch already did this.
    AlreadyDone,
    /// No known CLI is on `PATH`; nothing is written and the next launch looks again.
    NothingFound,
    /// These harness names were added.
    Added(Vec<&'static str>),
    /// The config could not be read or written; it is untouched.
    Failed(String),
}

/// Whether `executable` is a file on one of the `path` directories.
fn on_path(executable: &str, path: &std::ffi::OsStr) -> bool {
    std::env::split_paths(path).any(|dir| dir.join(executable).is_file())
}

/// The known harnesses whose executable is on `path` and whose key is not in `existing`.
fn wanted(path: &std::ffi::OsStr, existing: &[String]) -> Vec<&'static Known> {
    let mut found = Vec::new();
    for known in KNOWN {
        let taken = existing.iter().any(|key| key == known.name);
        if taken {
            continue;
        }
        if on_path(known.executable, path) {
            found.push(known);
        }
    }
    found
}

/// The keys already present in the `[workers]` table of `text` (empty when there is none or
/// the text does not parse; the edit itself refuses an unparsable file).
fn existing_keys(text: &str) -> Vec<String> {
    let Ok(document) = text.parse::<toml_edit::DocumentMut>() else {
        return Vec::new();
    };
    let Some(table) = document
        .get("workers")
        .and_then(|item| item.as_table_like())
    else {
        return Vec::new();
    };
    table.iter().map(|(key, _)| key.to_string()).collect()
}

fn marker_path(state_dir: &Path) -> PathBuf {
    state_dir.join(MARKER)
}

/// Add default `[workers]` lines to the config at `config`, once. `search_path` is the
/// `PATH` to look in (the caller passes the real one; tests pass a fixture directory).
pub fn seed(
    enabled: bool,
    config: &Path,
    state_dir: &Path,
    search_path: &std::ffi::OsStr,
) -> Seeded {
    if !enabled {
        return Seeded::Disabled;
    }
    if marker_path(state_dir).exists() {
        return Seeded::AlreadyDone;
    }
    let text = std::fs::read_to_string(config).unwrap_or_default();
    let found = wanted(search_path, &existing_keys(&text));
    if found.is_empty() {
        return Seeded::NothingFound;
    }
    let edits: Vec<Edit> = found
        .iter()
        .map(|known| Edit {
            table: "workers",
            key: known.name,
            value: Value::text(known.template),
        })
        .collect();
    if let Err(error) = config_edit::apply_edits(config, &edits) {
        return Seeded::Failed(error.to_string());
    }
    let names: Vec<&'static str> = found.iter().map(|known| known.name).collect();
    record_done(state_dir);
    Seeded::Added(names)
}

/// Leave the marker. A failure only means the next launch checks again; it adds nothing the
/// user already has, so it is not worth a notice.
fn record_done(state_dir: &Path) {
    let _ = std::fs::create_dir_all(state_dir);
    let _ = std::fs::write(marker_path(state_dir), b"1\n");
}

/// The notice for a result, or `None` when nothing happened worth saying.
pub fn notice(result: &Seeded) -> Option<String> {
    match result {
        Seeded::Added(names) => Some(format!(
            "Flaude added worker harnesses to your config ({}), so agents can delegate work into tabs.",
            names.join(", ")
        )),
        Seeded::Failed(reason) => Some(format!("Could not add worker harnesses: {reason}")),
        Seeded::Disabled | Seeded::AlreadyDone | Seeded::NothingFound => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;

    struct Rig {
        _root: tempfile::TempDir,
        bin: PathBuf,
        config: PathBuf,
        state: PathBuf,
    }

    fn rig(tools: &[&str]) -> Rig {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        for tool in tools {
            let file = bin.join(tool);
            std::fs::write(&file, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let config = root.path().join("config.toml");
        let state = root.path().join("state");
        Rig {
            _root: root,
            bin,
            config,
            state,
        }
    }

    fn run(rig: &Rig) -> Seeded {
        let path: OsString = rig.bin.clone().into_os_string();
        seed(true, &rig.config, &rig.state, &path)
    }

    #[test]
    fn found_tools_get_a_line_each_and_nothing_else_changes() {
        let rig = rig(&["claude", "prime-agent", "unrelated"]);
        std::fs::write(&rig.config, "# my notes\n[general]\nrestore_tabs = false\n").unwrap();
        let result = run(&rig);
        assert_eq!(result, Seeded::Added(vec!["claude", "prime-agent"]));
        let text = std::fs::read_to_string(&rig.config).unwrap();
        assert!(
            text.starts_with("# my notes\n[general]\nrestore_tabs = false\n"),
            "{text}"
        );
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        let workers = parsed.get("workers").unwrap();
        assert!(
            workers
                .get("claude")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("{prompt}")
        );
        assert!(workers.get("prime-agent").is_some());
        assert!(workers.get("codex").is_none());
    }

    #[test]
    fn it_happens_once_and_a_deleted_line_stays_deleted() {
        let rig = rig(&["opencode"]);
        assert!(matches!(run(&rig), Seeded::Added(_)));
        std::fs::write(&rig.config, "").unwrap();
        assert_eq!(run(&rig), Seeded::AlreadyDone);
        assert_eq!(std::fs::read_to_string(&rig.config).unwrap(), "");
    }

    #[test]
    fn a_key_the_user_set_is_never_overwritten() {
        let rig = rig(&["opencode", "codex"]);
        std::fs::write(&rig.config, "[workers]\nopencode = \"my-own {prompt}\"\n").unwrap();
        assert_eq!(run(&rig), Seeded::Added(vec!["codex"]));
        let text = std::fs::read_to_string(&rig.config).unwrap();
        assert!(text.contains("opencode = \"my-own {prompt}\""), "{text}");
    }

    #[test]
    fn without_a_known_tool_nothing_is_written_and_the_next_launch_looks_again() {
        let rig = rig(&["unrelated"]);
        assert_eq!(run(&rig), Seeded::NothingFound);
        assert!(!rig.config.exists());
        assert!(!marker_path(&rig.state).exists());
    }

    #[test]
    fn the_switch_off_does_nothing() {
        let rig = rig(&["claude"]);
        let path: OsString = rig.bin.clone().into_os_string();
        assert_eq!(
            seed(false, &rig.config, &rig.state, &path),
            Seeded::Disabled
        );
        assert!(!rig.config.exists());
    }

    #[test]
    fn a_config_that_is_not_toml_is_refused_and_untouched() {
        let rig = rig(&["claude"]);
        std::fs::write(&rig.config, "[general\nbroken").unwrap();
        let result = run(&rig);
        assert!(matches!(result, Seeded::Failed(_)), "{result:?}");
        assert_eq!(
            std::fs::read_to_string(&rig.config).unwrap(),
            "[general\nbroken"
        );
        assert!(!marker_path(&rig.state).exists());
        assert!(notice(&result).is_some());
    }

    #[test]
    fn a_minimal_launch_path_still_searches_the_usual_install_directories() {
        let home = Path::new("/Users/someone");
        let minimal = Some(OsString::from("/usr/bin:/bin"));
        let joined = search_path(minimal, Some(home));
        let dirs: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(
            dirs[0],
            PathBuf::from("/usr/bin"),
            "the process PATH comes first"
        );
        assert!(dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(dirs.contains(&home.join(".local/bin")));
    }

    #[test]
    fn every_seeded_template_carries_the_prompt_and_no_permission_bypass() {
        for known in KNOWN {
            assert!(known.template.contains("{prompt}"), "{}", known.name);
            assert!(!known.template.contains("dangerously"), "{}", known.name);
            assert!(!known.template.contains("bypass"), "{}", known.name);
            assert!(!known.template.contains("yolo"), "{}", known.name);
        }
    }
}
