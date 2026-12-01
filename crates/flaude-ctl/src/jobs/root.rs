//! The jobs root directory (SPEC §3.19.3): one private folder per user, every job inside it.

use flaude_proto::paths::{current_uid, ensure_secure_dir};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The jobs root for this process: `$FLAUDE_JOBS_DIR` when set (tests), else
/// `~/Library/Application Support/Flaude/jobs`.
pub fn jobs_root() -> Result<PathBuf, String> {
    let override_dir = std::env::var_os("FLAUDE_JOBS_DIR").filter(|dir| !dir.is_empty());
    let home = std::env::var_os("HOME");
    root_from(override_dir.as_deref(), home.as_deref())
}

/// Pure resolution, so tests never touch process environment.
pub fn root_from(override_dir: Option<&OsStr>, home: Option<&OsStr>) -> Result<PathBuf, String> {
    if let Some(dir) = override_dir.filter(|dir| !dir.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = home
        .filter(|home| !home.is_empty())
        .ok_or("cannot locate the jobs directory (HOME unset)")?;
    Ok(Path::new(home).join("Library/Application Support/Flaude/jobs"))
}

/// Make sure the root is safe to use: created 0700 if missing, a symlink at the path is
/// rejected instead of followed, and a foreign owner is refused (SPEC §3.19.3, §3.19.8).
/// Reuses the run-dir checks of `flaude_proto::paths`.
pub fn ensure_root_at(root: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    ensure_secure_dir(root, current_uid())
        .map_err(|error| format!("cannot use the jobs directory {}: {error}", root.display()))?;
    Ok(root.to_path_buf())
}

/// Resolve this process's root and [`ensure_root_at`] it.
pub fn ensure_jobs_root() -> Result<PathBuf, String> {
    let root = jobs_root()?;
    ensure_root_at(&root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    #[test]
    fn the_override_wins_over_home() {
        let t = tempfile::tempdir().unwrap();
        let root = root_from(Some(t.path().as_os_str()), Some(OsStr::new("/home/x"))).unwrap();
        assert_eq!(root, t.path());
    }

    #[test]
    fn an_empty_override_falls_back_to_home() {
        let root = root_from(Some(OsStr::new("")), Some(OsStr::new("/home/x"))).unwrap();
        let jobs = Path::new("/home/x").join("Library/Application Support/Flaude/jobs");
        assert_eq!(root, jobs);
    }

    #[test]
    fn no_home_and_no_override_is_an_error() {
        assert!(root_from(None, None).is_err());
        assert!(root_from(None, Some(OsStr::new(""))).is_err());
    }

    #[test]
    fn a_missing_root_is_created_private() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("jobs");
        ensure_root_at(&root).unwrap();
        let meta = fs::symlink_metadata(&root).unwrap();
        assert!(meta.file_type().is_dir());
        assert_eq!(meta.permissions().mode() & 0o7777, 0o700);
    }

    #[test]
    fn a_symlink_at_the_root_is_refused_untouched() {
        let t = tempfile::tempdir().unwrap();
        let target = t.path().join("real");
        fs::create_dir(&target).unwrap();
        let link = t.path().join("jobs");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let error = ensure_root_at(&link).err().unwrap();
        assert!(error.contains("cannot use the jobs directory"), "{error}");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn a_root_with_loose_permissions_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("jobs");
        fs::DirBuilder::new().mode(0o755).create(&root).unwrap();
        let error = ensure_root_at(&root).err().unwrap();
        assert!(error.contains("mode 755"), "{error}");
    }
}
