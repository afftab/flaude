//! Keeps Claude Code's Flaude hooks installed (SPEC §3.8.5). Agent status, activity and
//! sub-agent rows all come from those hooks, so an agent sidebar without them does almost
//! nothing: on launch, when Claude Code is installed and a hook is missing, the missing
//! entries are merged into its `settings.json` through the same installer as
//! `flaude-ctl install-hooks` (timestamped backup, atomic write, never touches a file it
//! cannot parse). `general.install_hooks = false` turns this off. The status-line bridge
//! (SPEC §3.11.3) wraps one of the user's own commands and stays an explicit command.

use flaude_ctl::install::{self, Agent, Outcome};
use std::path::{Path, PathBuf};

/// What a launch-time check did.
#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    /// `general.install_hooks` is off.
    Disabled,
    /// Claude Code has no config directory here: nothing to install into.
    NoClaudeConfig,
    /// Every hook was there already; nothing was written.
    AlreadyInstalled,
    /// Missing hooks were added; `backup` names the copy of the previous file, if there was one.
    Installed { backup: Option<PathBuf> },
    /// The settings could not be read or written; the file is untouched.
    Failed(String),
}

/// Claude Code's user settings file: `$CLAUDE_CONFIG_DIR/settings.json`, else
/// `~/.claude/settings.json` (the installer's own rule).
pub fn settings_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    Agent::Claude
        .default_path(home.as_deref(), config_dir.as_deref())
        .ok()
}

/// Whether every Flaude hook is present in the settings file at `path`.
pub fn is_installed(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(root) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    install::installed_events(&root).len() == Agent::Claude.events().len()
}

/// Install the missing hooks into `settings`, unless disabled or Claude Code has no config
/// directory. A first install into a machine that never ran Claude Code is not Flaude's job.
pub fn ensure_installed(enabled: bool, settings: &Path) -> Check {
    if !enabled {
        return Check::Disabled;
    }
    let claude_dir_exists = settings.parent().is_some_and(Path::is_dir);
    if !claude_dir_exists {
        return Check::NoClaudeConfig;
    }
    if is_installed(settings) {
        return Check::AlreadyInstalled;
    }
    match install::apply(settings, Agent::Claude, true, false) {
        Ok(Outcome::Written { backup }) => Check::Installed { backup },
        Ok(_) => Check::AlreadyInstalled,
        Err(reason) => Check::Failed(reason),
    }
}

/// The notice shown for a result, or `None` when nothing happened worth saying.
pub fn notice(result: &Check) -> Option<String> {
    match result {
        Check::Installed { backup } => {
            let kept = backup
                .as_ref()
                .map(|path| format!(" A backup of your settings is at {}.", path.display()))
                .unwrap_or_default();
            Some(format!(
                "Flaude installed its Claude Code hooks, so agent status and sub-agents show. Start a new Claude session to use them.{kept}"
            ))
        }
        Check::Failed(reason) => Some(format!("Could not install the Claude Code hooks: {reason}")),
        Check::Disabled | Check::NoClaudeConfig | Check::AlreadyInstalled => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude_dir() -> (tempfile::TempDir, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude");
        std::fs::create_dir(&dir).unwrap();
        let settings = dir.join("settings.json");
        (home, settings)
    }

    #[test]
    fn missing_hooks_are_installed_with_a_backup_and_the_users_keys_survive() {
        let (_home, settings) = claude_dir();
        std::fs::write(&settings, r#"{"model":"opus","env":{"A":"1"}}"#).unwrap();
        let result = ensure_installed(true, &settings);
        let Check::Installed { backup } = result else {
            panic!("expected an install, got {result:?}");
        };
        assert!(
            backup.is_some_and(|path| path.exists()),
            "the old file is kept"
        );
        assert!(is_installed(&settings));
        let text = std::fs::read_to_string(&settings).unwrap();
        assert!(
            text.contains("\"model\"") && text.contains("opus"),
            "{text}"
        );
        assert!(text.contains("SubagentStart") && text.contains("SubagentStop"));
    }

    #[test]
    fn a_second_launch_writes_nothing() {
        let (_home, settings) = claude_dir();
        assert!(matches!(
            ensure_installed(true, &settings),
            Check::Installed { .. }
        ));
        let before = std::fs::metadata(&settings).unwrap().modified().unwrap();
        let backups_before = std::fs::read_dir(settings.parent().unwrap())
            .unwrap()
            .count();
        assert_eq!(ensure_installed(true, &settings), Check::AlreadyInstalled);
        assert_eq!(
            std::fs::metadata(&settings).unwrap().modified().unwrap(),
            before
        );
        assert_eq!(
            std::fs::read_dir(settings.parent().unwrap())
                .unwrap()
                .count(),
            backups_before,
            "no backup pile-up"
        );
    }

    #[test]
    fn the_switch_off_and_a_machine_without_claude_are_left_alone() {
        let (_home, settings) = claude_dir();
        assert_eq!(ensure_installed(false, &settings), Check::Disabled);
        assert!(!settings.exists());
        let nowhere = settings
            .parent()
            .unwrap()
            .join("missing")
            .join("settings.json");
        assert_eq!(ensure_installed(true, &nowhere), Check::NoClaudeConfig);
        assert!(!nowhere.exists());
    }

    #[test]
    fn a_settings_file_that_is_not_json_is_refused_and_untouched() {
        let (_home, settings) = claude_dir();
        std::fs::write(&settings, "{ this is not json").unwrap();
        let result = ensure_installed(true, &settings);
        assert!(matches!(result, Check::Failed(_)), "{result:?}");
        assert_eq!(
            std::fs::read_to_string(&settings).unwrap(),
            "{ this is not json"
        );
        assert!(notice(&result).is_some_and(|text| text.contains("Could not install")));
    }

    #[test]
    fn only_an_install_or_a_failure_is_worth_a_notice() {
        assert_eq!(notice(&Check::AlreadyInstalled), None);
        assert_eq!(notice(&Check::Disabled), None);
        assert_eq!(notice(&Check::NoClaudeConfig), None);
        assert!(notice(&Check::Installed { backup: None }).is_some());
    }
}
