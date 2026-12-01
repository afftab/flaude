//! Keeping a tab's working directory in step with its shell (SPEC §3.4.2, §3.9.5).
//!
//! libghostty's embedded runtime never emits the `PWD` action, so the directory is read
//! from the tab's foreground process on the events that can follow a `cd`: a finished
//! command, a prompt mark, a title change, activation. Callers that need the value now
//! (a pin, a spawned tab inheriting it, the session write) read it synchronously. Every
//! read goes through the `set_cwd` intent and is coalesced (SPEC §7.1.3e); a failed read
//! keeps the stored directory.

use super::{Action, Controller};
use crate::agent_detect::process;
use crate::tabs::TabId;

use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The actions after which a tab's directory may have changed: a program that sets the
/// terminal title may just have started, and a finished command or a prompt mark means the
/// shell is back in the foreground (SPEC §3.10.2).
pub(crate) fn action_refreshes_cwd(action: &Action) -> bool {
    matches!(
        action,
        Action::SetTitle(_) | Action::SetTabTitle(_) | Action::CommandFinished | Action::ShellReady
    )
}

/// What a directory read means for the stored value: `None` keeps the current directory
/// (the pid is gone or the path is unreadable), an identical path changes nothing, and a
/// new path is the update to apply. The kernel reports the *physical* path (`/private/tmp`
/// for `/tmp` on macOS), so a logical spelling that names the same directory is kept.
pub(crate) fn cwd_update(current: &Path, found: Option<PathBuf>) -> Option<PathBuf> {
    let found = found?;
    if found.as_path() == current || same_directory(current, &found) {
        return None;
    }
    Some(found)
}

/// Whether two paths name the same directory, following symlinks. A path that cannot be
/// resolved (the directory is gone) is never the same as another.
fn same_directory(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The pid whose directory represents the tab: its shell whenever the foreground process is
/// a program the shell runs (a `vim` with `autochdir`, a daemon that `cd`s elsewhere), else
/// the foreground process itself (a plain shell). `root` is the shell as
/// [`snapshot::tab_root`] finds it, `None` when the walk gave up.
pub(crate) fn cwd_source_pid(foreground: i32, root: Option<i32>) -> i32 {
    root.filter(|root| *root != foreground)
        .unwrap_or(foreground)
}

impl Controller {
    /// The directory of the tab's shell (its foreground process when that is the shell
    /// itself), when it can be read; a program the shell runs does not move the tab.
    fn read_cwd(&self, id: TabId) -> Option<PathBuf> {
        let foreground = self.runtime(id)?.handle()?.foreground_pid()?;
        let app_pid = std::process::id() as i32;
        let root = crate::activity::shell_of(app_pid, foreground);
        let shell = cwd_source_pid(foreground, root);
        process::cwd(shell).or_else(|| process::cwd(foreground))
    }

    fn stored_cwd(&self, id: TabId) -> Option<PathBuf> {
        self.store
            .read(|store| store.get(id).map(|tab| tab.cwd.clone()))
    }

    /// Queue the tab's current directory; applied at most once per 100 ms.
    pub(crate) fn refresh_cwd(self: &Rc<Self>, id: TabId) {
        let Some(current) = self.stored_cwd(id) else {
            return;
        };
        if let Some(cwd) = cwd_update(&current, self.read_cwd(id)) {
            self.queue_cwd(id, cwd);
        }
    }

    /// Apply the tab's current directory now, for callers that need the value immediately.
    pub(crate) fn refresh_cwd_now(&self, id: TabId) {
        let Some(current) = self.stored_cwd(id) else {
            return;
        };
        if let Some(cwd) = cwd_update(&current, self.read_cwd(id)) {
            self.pending.forget_cwd(id);
            self.store.update(|store| store.set_cwd(id, cwd));
        }
    }

    /// Refresh every tab's directory before the session is written (SPEC §8.1).
    pub(crate) fn refresh_all_cwds(&self) {
        let ids: Vec<TabId> = self
            .store
            .read(|store| store.tabs().iter().map(|tab| tab.id).collect());
        for id in ids {
            self.refresh_cwd_now(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(tag: &str) -> Action {
        match tag {
            "title" => Action::SetTitle("t".into()),
            "tab-title" => Action::SetTabTitle("t".into()),
            "finished" => Action::CommandFinished,
            "prompt" => Action::ShellReady,
            "pwd" => Action::Pwd("/x".into()),
            _ => Action::RingBell,
        }
    }

    #[test]
    fn only_directory_following_actions_refresh() {
        for tag in ["title", "tab-title", "finished", "prompt"] {
            assert!(action_refreshes_cwd(&action(tag)), "{tag} refreshes");
        }
        for tag in ["pwd", "bell"] {
            assert!(
                !action_refreshes_cwd(&action(tag)),
                "{tag} does not refresh"
            );
        }
    }

    #[test]
    fn the_shell_is_the_directory_source_unless_it_is_the_foreground_process() {
        // a plain shell: nothing changes
        assert_eq!(cwd_source_pid(10, Some(10)), 10);
        // vim (50) runs under the shell (10): the tab follows the shell, not vim's `cd`
        assert_eq!(cwd_source_pid(50, Some(10)), 10);
        // the walk gave up: the foreground process is all there is
        assert_eq!(cwd_source_pid(50, None), 50);
    }

    #[test]
    fn a_failed_read_keeps_the_current_directory() {
        let current = PathBuf::from("/work");
        assert_eq!(cwd_update(&current, None), None);
        assert_eq!(cwd_update(&current, Some(current.clone())), None);
    }

    #[test]
    fn a_new_directory_is_the_update() {
        let current = PathBuf::from("/work");
        assert_eq!(
            cwd_update(&current, Some(PathBuf::from("/tmp"))),
            Some(PathBuf::from("/tmp"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_spelling_of_the_same_directory_is_kept() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("flaude-cwd-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = base.join("link");
        symlink(&real, &link).unwrap();
        assert_eq!(cwd_update(&link, Some(real.clone())), None);
        assert_eq!(
            cwd_update(&real, Some(link)),
            None,
            "the other way round too"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
