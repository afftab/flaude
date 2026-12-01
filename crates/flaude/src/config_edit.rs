//! Comment-preserving edits of `config.toml` (SPEC §3.14.5).
//!
//! The settings window writes keys straight into the user's file with [`toml_edit`], which
//! keeps every comment, blank line, key order and unknown key on the lines it does not touch.
//! The write itself is atomic: a fresh temp file in the same directory, then a rename. An
//! unparsable existing file is refused — its bytes are never changed.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

/// One key assignment: `table.key = value` (`table` may be empty for a top-level key).
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub table: &'static str,
    pub key: &'static str,
    pub value: Value,
}

/// A TOML value small enough for every Flaude setting.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Str(String),
    Int(i64),
    Float(f64),
}

impl Value {
    pub fn boolean(on: bool) -> Value {
        Value::Bool(on)
    }

    pub fn text(raw: impl Into<String>) -> Value {
        Value::Str(raw.into())
    }
}

impl From<&Value> for toml_edit::Item {
    fn from(value: &Value) -> toml_edit::Item {
        let rendered = match value {
            Value::Bool(on) => toml_edit::Value::from(*on),
            Value::Str(text) => toml_edit::Value::from(text.as_str()),
            Value::Int(number) => toml_edit::Value::from(*number),
            Value::Float(number) => toml_edit::Value::from(*number),
        };
        toml_edit::Item::Value(rendered)
    }
}

/// Why a write did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The existing file is not valid TOML; its bytes are untouched.
    InvalidToml(String),
    /// Reading, creating the temp file or renaming failed.
    Io(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::InvalidToml(message) => write!(f, "invalid TOML: {message}"),
            EditError::Io(message) => write!(f, "{message}"),
        }
    }
}

impl From<std::io::Error> for EditError {
    fn from(error: std::io::Error) -> EditError {
        EditError::Io(error.to_string())
    }
}

/// Apply `edits` to the document text, returning the new text. Pure: no file is touched, so
/// the tests below cover the exact bytes the atomic writer writes.
pub fn apply_edits_to_text(text: &str, edits: &[Edit]) -> Result<String, EditError> {
    let mut document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| EditError::InvalidToml(error.to_string()))?;
    for edit in edits {
        let mut item: toml_edit::Item = (&edit.value).into();
        if edit.table.is_empty() {
            let old = document.as_table().get(edit.key).cloned();
            keep_decor(&mut item, old.as_ref());
            document.insert(edit.key, item);
            continue;
        }
        // Indexing a missing table would create an *inline* one; make a real `[table]`
        // header instead, appended after everything the user already has.
        if !document.as_table().contains_key(edit.table) {
            document[edit.table] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        let old = document[edit.table]
            .as_table_like()
            .and_then(|table| table.get(edit.key))
            .cloned();
        keep_decor(&mut item, old.as_ref());
        document[edit.table][edit.key] = item;
    }
    Ok(document.to_string())
}

/// Give the new value the old value's decor: the space after `=` and any trailing
/// `# comment` live there, and overwriting the item would drop both (SPEC §3.14.6(e)).
/// A missing or non-value old item leaves the fresh default decor.
fn keep_decor(item: &mut toml_edit::Item, old: Option<&toml_edit::Item>) {
    let toml_edit::Item::Value(new_value) = item else {
        return;
    };
    let Some(toml_edit::Item::Value(old_value)) = old else {
        return;
    };
    *new_value.decor_mut() = old_value.decor().clone();
}

/// Apply every edit in one atomic write (temp file + rename). A missing file is created with
/// only the changed keys; an unparsable file is refused unchanged. A symlinked `config.toml`
/// (dotfiles) is resolved first so the real file is replaced and the link survives. The mode
/// of an existing file is kept; a new file gets the process umask default (0644 typically).
pub fn apply_edits(path: &Path, edits: &[Edit]) -> Result<(), EditError> {
    let target = resolve(path);
    let existing = match std::fs::read_to_string(&target) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(EditError::Io(format!("{}: {error}", target.display()))),
    };
    let text = existing.as_deref().unwrap_or("");
    let new_text = apply_edits_to_text(text, edits)?;
    write_atomic(&target, new_text.as_bytes(), existing.is_some())
}

/// The real file behind `path` when it is a symlink; `path` itself when it does not exist
/// yet (a new file is created at the given location) or cannot be resolved.
fn resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Replace `path` with `bytes` through a temp file in the same directory. The mode comes from
/// the existing file when there is one (`preserve_mode`), else from the umask; it is applied
/// when the temp file is created, never afterwards. The temp file is synced before the
/// rename and removed on any failure, so no stray `.config.toml.flaude-new` is left behind.
fn write_atomic(path: &Path, bytes: &[u8], preserve_mode: bool) -> Result<(), EditError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let directory = path.parent().unwrap_or(Path::new("."));
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = directory.join(format!(".{file_name}.flaude-new.{}", std::process::id()));
    let result = write_temp(&temp, path, bytes, preserve_mode)
        .and_then(|()| Ok(std::fs::rename(&temp, path)?));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn write_temp(
    temp: &Path,
    target: &Path,
    bytes: &[u8],
    preserve_mode: bool,
) -> Result<(), EditError> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    if preserve_mode && let Ok(meta) = std::fs::metadata(target) {
        let mode = meta.permissions().mode() & 0o777;
        options.mode(mode);
    }
    let mut handle = options.open(temp)?;
    handle.write_all(bytes)?;
    handle.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_config() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn set_compact(path: &std::path::Path, on: bool) -> Result<(), EditError> {
        apply_edits(
            path,
            &[Edit {
                table: "sidebar",
                key: "compact",
                value: Value::Bool(on),
            }],
        )
    }

    #[test]
    fn an_inline_comment_survives_the_edit() {
        let original = "[sidebar]\ncompact = false   # keep rows tall\n";
        let edited = apply_edits_to_text(
            original,
            &[Edit {
                table: "sidebar",
                key: "compact",
                value: Value::Bool(true),
            }],
        )
        .unwrap();
        assert_eq!(edited, "[sidebar]\ncompact = true   # keep rows tall\n");
    }

    #[test]
    fn every_value_type_keeps_its_inline_comment_and_spacing() {
        let original = concat!(
            "[t]\n",
            "flag = true # on by default\n",
            "name = \"Cat\" # cuddly\n",
            "count = 3 # three\n",
            "ratio = 1.5 # half\n",
        );
        let edited = apply_edits_to_text(
            original,
            &[
                Edit {
                    table: "t",
                    key: "flag",
                    value: Value::Bool(false),
                },
                Edit {
                    table: "t",
                    key: "name",
                    value: Value::text("Dog"),
                },
                Edit {
                    table: "t",
                    key: "count",
                    value: Value::Int(4),
                },
                Edit {
                    table: "t",
                    key: "ratio",
                    value: Value::Float(2.5),
                },
            ],
        )
        .unwrap();
        assert_eq!(
            edited,
            concat!(
                "[t]\n",
                "flag = false # on by default\n",
                "name = \"Dog\" # cuddly\n",
                "count = 4 # three\n",
                "ratio = 2.5 # half\n",
            )
        );
    }

    #[test]
    fn comments_around_the_table_header_survive() {
        let original = "# header note\n[t] # table comment\nflag = true\n";
        let edited = apply_edits_to_text(
            original,
            &[Edit {
                table: "t",
                key: "flag",
                value: Value::Bool(false),
            }],
        )
        .unwrap();
        assert_eq!(edited, "# header note\n[t] # table comment\nflag = false\n");
    }

    #[test]
    fn comments_and_unknown_keys_survive_a_write() {
        let original = "# my settings\n[general]\nrestore_tabs = false # keep\nfuture_key = 42\n\n[sidebar]\ncompact = false\n";
        let edited = apply_edits_to_text(
            original,
            &[Edit {
                table: "sidebar",
                key: "compact",
                value: Value::Bool(true),
            }],
        )
        .unwrap();
        for line in [
            "# my settings",
            "restore_tabs = false # keep",
            "future_key = 42",
            "",
            "[sidebar]",
        ] {
            assert!(
                edited.lines().any(|l| l == line),
                "line {line:?} missing in:\n{edited}"
            );
        }
        assert!(edited.contains("compact = true"));
        assert!(!edited.contains("compact = false"));
    }

    #[test]
    fn the_worker_and_jobs_tables_survive_a_settings_write() {
        // `[workers]` and `[jobs]` (SPEC §3.19) are flaude-ctl's tables; a Settings write
        // must keep them byte for byte (SPEC §3.14.5: unknown keys are preserved).
        let original = concat!(
            "[workers]\n",
            "opencode = \"opencode run {prompt}\" # the template stays\n",
            "\n",
            "[jobs]\n",
            "max_running = 2\n",
            "\n",
            "[sidebar]\n",
            "compact = false\n",
        );
        let edited = apply_edits_to_text(
            original,
            &[Edit {
                table: "sidebar",
                key: "compact",
                value: Value::Bool(true),
            }],
        )
        .unwrap();
        for line in [
            "[workers]",
            "opencode = \"opencode run {prompt}\" # the template stays",
            "[jobs]",
            "max_running = 2",
        ] {
            assert!(
                edited.lines().any(|l| l == line),
                "line {line:?} missing in:\n{edited}"
            );
        }
        assert!(edited.contains("compact = true"));
    }

    #[test]
    fn untouched_lines_stay_byte_identical() {
        let original = "[general]\ndefault_cwd = \"/tmp\" # note\n\n[sidebar]\ncompact=false\n";
        let edited = apply_edits_to_text(
            original,
            &[Edit {
                table: "sidebar",
                key: "compact",
                value: Value::Bool(true),
            }],
        )
        .unwrap();
        // Every line except the one edited is byte-identical; the edited key keeps its
        // cramped layout because the new value inherits the old value's decor.
        assert_eq!(
            edited,
            "[general]\ndefault_cwd = \"/tmp\" # note\n\n[sidebar]\ncompact=true\n"
        );
    }

    #[test]
    fn new_table_is_appended_after_existing_ones() {
        let edited = apply_edits_to_text(
            "[general]\nrestore_tabs = true\n",
            &[Edit {
                table: "notifications",
                key: "sound",
                value: Value::Bool(true),
            }],
        )
        .unwrap();
        assert_eq!(
            edited,
            "[general]\nrestore_tabs = true\n\n[notifications]\nsound = true\n"
        );
    }

    #[test]
    fn missing_file_is_created_with_only_the_changed_keys() {
        let dir = tmp_config();
        let path = dir.path().join("config.toml");
        set_compact(&path, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[sidebar]\ncompact = true\n"
        );
        // and the parent directory is created when it does not exist yet
        let nested = dir.path().join("a/b/config.toml");
        apply_edits(
            &nested,
            &[Edit {
                table: "appearance",
                key: "mode",
                value: Value::text("dark"),
            }],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&nested).unwrap(),
            "[appearance]\nmode = \"dark\"\n"
        );
    }

    #[test]
    fn invalid_file_is_refused_and_untouched() {
        let dir = tmp_config();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[general\n").unwrap();
        let error = set_compact(&path, true).unwrap_err();
        assert!(matches!(error, EditError::InvalidToml(_)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[general\n");
    }

    #[test]
    fn repeated_writes_are_idempotent() {
        let dir = tmp_config();
        let path = dir.path().join("config.toml");
        apply_edits(
            &path,
            &[Edit {
                table: "sidebar",
                key: "width",
                value: Value::Int(240),
            }],
        )
        .unwrap();
        let once = std::fs::read_to_string(&path).unwrap();
        apply_edits(
            &path,
            &[Edit {
                table: "sidebar",
                key: "width",
                value: Value::Int(240),
            }],
        )
        .unwrap();
        let twice = std::fs::read_to_string(&path).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn value_types_render_as_toml() {
        let edited = apply_edits_to_text(
            "",
            &[
                Edit {
                    table: "t",
                    key: "flag",
                    value: Value::Bool(false),
                },
                Edit {
                    table: "t",
                    key: "name",
                    value: Value::text("Catppuccin Mocha"),
                },
                Edit {
                    table: "t",
                    key: "count",
                    value: Value::Int(7),
                },
                Edit {
                    table: "t",
                    key: "ratio",
                    value: Value::Float(1.5),
                },
            ],
        )
        .unwrap();
        assert_eq!(
            edited,
            "[t]\nflag = false\nname = \"Catppuccin Mocha\"\ncount = 7\nratio = 1.5\n"
        );
    }

    #[test]
    fn atomic_write_keeps_the_existing_file_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_config();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        set_compact(&path, true).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // no temp file is left behind
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn a_symlinked_config_is_written_through_not_replaced() {
        let dir = tmp_config();
        let real_dir = dir.path().join("dotfiles");
        let link_dir = dir.path().join("links");
        std::fs::create_dir_all(&real_dir).unwrap();
        std::fs::create_dir_all(&link_dir).unwrap();
        let real = real_dir.join("config.toml");
        std::fs::write(&real, "[sidebar]\ncompact = false\n").unwrap();
        let link = link_dir.join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        set_compact(&link, true).unwrap();
        assert!(link.is_symlink(), "the symlink must survive the write");
        assert_eq!(
            std::fs::canonicalize(&real).unwrap(),
            std::fs::canonicalize(&link).unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            "[sidebar]\ncompact = true\n"
        );
    }

    #[test]
    fn a_failed_rename_removes_the_temp_file() {
        let dir = tmp_config();
        let path = dir.path().join("config.toml");
        std::fs::create_dir_all(&path).unwrap();
        // `apply_edits` refuses a directory before writing; call the writer directly so the
        // failure happens at the rename, after the temp file exists.
        let error = write_atomic(&path, b"[sidebar]\ncompact = true\n", false).unwrap_err();
        assert!(matches!(error, EditError::Io(_)));
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("config.toml")]);
    }

    #[test]
    fn a_read_only_directory_is_refused_without_leaving_a_temp_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_config();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[sidebar]\ncompact = false\n").unwrap();
        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = set_compact(&path, true);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(result.is_err(), "a read-only directory cannot be written");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[sidebar]\ncompact = false\n"
        );
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("config.toml")]);
    }

    #[test]
    fn several_edits_lands_in_one_write() {
        let dir = tmp_config();
        let path = dir.path().join("config.toml");
        apply_edits(
            &path,
            &[
                Edit {
                    table: "appearance",
                    key: "custom_themes",
                    value: Value::Bool(true),
                },
                Edit {
                    table: "appearance",
                    key: "light_theme",
                    value: Value::text("Catppuccin Latte"),
                },
                Edit {
                    table: "appearance",
                    key: "dark_theme",
                    value: Value::text("Catppuccin Mocha"),
                },
            ],
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "[appearance]\ncustom_themes = true\nlight_theme = \"Catppuccin Latte\"\ndark_theme = \"Catppuccin Mocha\"\n"
        );
    }
}
