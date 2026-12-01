//! Claude Code's hooks and "Set Up Agent Status…" (SPEC §3.8.5, §7.6, §3.11.3). The hooks are
//! installed automatically when Claude Code is present and they are missing
//! (`general.install_hooks`); the dialog still shows the exact `flaude-ctl` commands that
//! preview, install and remove them and the optional status-line bridge, which Flaude never
//! runs itself because it wraps one of the user's own commands.

use super::Controller;
use crate::clipboard;
use crate::controller::platform::shell_quote;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn};
use objc2_foundation::NSString;

/// The directories searched for worker CLIs: `PATH` plus the usual install directories, or in a debug build the fixture
/// directory named by `FLAUDE_DEBUG_WORKER_PATH` (a test must not depend on what the
/// machine has installed).
fn worker_search_path() -> std::ffi::OsString {
    #[cfg(debug_assertions)]
    if let Some(fixture) = std::env::var_os("FLAUDE_DEBUG_WORKER_PATH") {
        return fixture;
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    crate::worker_seed::search_path(std::env::var_os("PATH"), home.as_deref())
}

/// The command list shown in the alert and copied by "Copy Commands".
pub fn commands_text(ctl: &str) -> String {
    let ctl = shell_quote(ctl);
    let lines = [
        "# Preview the changes (writes nothing)".to_string(),
        format!("{ctl} install-hooks claude --dry-run"),
        String::new(),
        "# Install the hooks".to_string(),
        format!("{ctl} install-hooks claude"),
        String::new(),
        "# Remove them again".to_string(),
        format!("{ctl} uninstall-hooks claude"),
        String::new(),
        "# Optional: learn the session title from Claude Code's status line (keeps your own"
            .to_string(),
        "# status line; a project-level statusLine setting overrides it)".to_string(),
        format!("{ctl} install-statusline --dry-run"),
        format!("{ctl} install-statusline"),
        format!("{ctl} uninstall-statusline"),
    ];
    lines.join("\n")
}

impl Controller {
    /// Whether this launch may touch Claude Code's and Flaude's real config files: the owner
    /// instance only. A launch driven by the input driver is refused unless a test opts in
    /// with `FLAUDE_DEBUG_HOOKS_INSTALL`, so a rig can never touch a real `~/.claude`.
    fn may_set_up_agents(&self) -> bool {
        if !self.session.is_owner() {
            return false;
        }
        #[cfg(debug_assertions)]
        if crate::debug_input::is_driving()
            && std::env::var_os("FLAUDE_DEBUG_HOOKS_INSTALL").is_none()
        {
            return false;
        }
        true
    }

    /// Add Claude Code's hooks when they are missing (SPEC §3.8.5), while
    /// `general.install_hooks` is on. Worker delegation is set up in the same step.
    pub fn ensure_agent_hooks(&self) {
        if !self.may_set_up_agents() {
            return;
        }
        let enabled = self.settings().config.general.install_hooks;
        if let Some(path) = crate::agent_hooks::settings_path() {
            let check = crate::agent_hooks::ensure_installed(enabled, &path);
            if let Some(text) = crate::agent_hooks::notice(&check) {
                self.show_notice(&text);
            }
            self.ensure_delegation_instructions(enabled, &path);
        }
        self.ensure_worker_harnesses(enabled);
    }

    /// Keep the orchestrator instructions block in Claude Code's `CLAUDE.md`, beside its
    /// `settings.json` (SPEC §3.19.11), so Claude delegates through `flaude-ctl spawn`.
    fn ensure_delegation_instructions(&self, enabled: bool, settings: &std::path::Path) {
        let Some(dir) = settings.parent().filter(|dir| dir.is_dir()) else {
            return;
        };
        if !enabled {
            return;
        }
        let file = dir.join("CLAUDE.md");
        if let Err(reason) = flaude_ctl::orchestration::install(&file) {
            self.show_notice(&format!("Could not add delegation instructions: {reason}"));
        }
    }

    /// Seed the `[workers]` table once (SPEC §3.19.11).
    fn ensure_worker_harnesses(&self, enabled: bool) {
        let config = crate::config::Config::path();
        let state = crate::persist::state_dir();
        let path = worker_search_path();
        let seeded = crate::worker_seed::seed(enabled, &config, &state, &path);
        if let Some(text) = crate::worker_seed::notice(&seeded) {
            self.show_notice(&text);
        }
    }

    /// Show the setup commands; "Copy Commands" puts them on the clipboard.
    pub fn show_agent_setup(&self) {
        let ctl = self.ctl_path();
        let ctl_text = match ctl {
            Some(path) => path.display().to_string(),
            None => "flaude-ctl".to_string(),
        };
        let commands = commands_text(&ctl_text);
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str("Set Up Agent Status"));
        let info = format!(
            "Flaude adds its Claude Code hooks by itself when they are missing (switch: Settings ▸ \
             Install agent hooks), with a backup of your settings. These commands preview, \
             install and remove them by hand, set up the optional status-line bridge (Claude's \
             own session title), and `flaude-ctl doctor` run in a tab finds out why a tab shows \
             no agent activity.\n\n{commands}"
        );
        alert.setInformativeText(&NSString::from_str(&info));
        alert.addButtonWithTitle(&NSString::from_str("Copy Commands"));
        alert.addButtonWithTitle(&NSString::from_str("Close"));
        if alert.runModal() == NSAlertFirstButtonReturn {
            clipboard::write_text(&commands);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_every_command_for_claude() {
        let text = commands_text("/Applications/Flaude.app/Contents/MacOS/flaude-ctl");
        assert!(text.contains("install-hooks claude --dry-run"));
        assert!(text.contains("uninstall-hooks claude"));
        assert!(text.lines().any(|l| l.ends_with("install-hooks claude")));
        // the Codex installer is gone (SPEC §1.2.7)
        assert!(!text.contains("codex"));
    }

    #[test]
    fn lists_the_status_line_bridge_commands() {
        let text = commands_text("/Applications/Flaude.app/Contents/MacOS/flaude-ctl");
        assert!(text.contains("install-statusline --dry-run"));
        assert!(text.lines().any(|l| l.ends_with("install-statusline")));
        assert!(text.contains("uninstall-statusline"));
        // the dry run comes first
        let dry_run = text.find("install-statusline --dry-run").unwrap();
        let install = text.find(" install-statusline\n").unwrap();
        assert!(dry_run < install);
    }

    #[test]
    fn paths_with_spaces_are_quoted() {
        let text = commands_text("/Users/a b/flaude-ctl");
        assert!(text.contains("'/Users/a b/flaude-ctl' install-hooks claude"));
    }
}
