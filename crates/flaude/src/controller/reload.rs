//! Live reload (SPEC §4.3.2c): when a Ghostty config file or Flaude's `config.toml` changes,
//! rebuild everything from disk and apply it without restarting.

use super::settings::Settings;
use super::{Controller, with_controller};
use crate::config::Config;
use crate::ghostty;
use crate::watch;

/// Called by the file watcher (main thread, debounced).
pub fn reload_all_configs() {
    with_controller(|controller| controller.reload_everything());
}

impl Controller {
    /// Re-read Flaude's config and Ghostty's config and apply both.
    pub(crate) fn reload_everything(&self) {
        let settings = Settings::new(Config::load());
        let extra = settings.config.ghostty_extra_config();
        self.apply_settings(settings);
        let (themes, theme_notices) = crate::themes::resolved_themes_reported(
            &self.settings().config.appearance,
            extra.as_deref(),
        );
        let ghostty_config = ghostty::Config::load(extra.as_deref(), &themes);
        let diagnostics = ghostty_config.diagnostics.clone();
        // `update_config` fires CONFIG_CHANGE synchronously with the config libghostty
        // actually applied — including its light/dark conditional resolution (`theme =
        // light:L,dark:D`). That resolved config is the one worth reading tokens from:
        // Flaude's own `Config::load` finalizes with libghostty's default conditional state
        // (theme = light), so recomputing tokens here after the callback would overwrite a
        // dark resolution with the light theme every time.
        self.ghostty.update_config(ghostty_config);
        // One notice per reload: a repaired theme name beats the raw Ghostty diagnostics
        // (which would also fire for the same broken `theme` line, but less clearly).
        if let Some(first) = theme_notices.first() {
            self.show_notice(first);
        } else if let Some(first) = diagnostics.first() {
            let count = diagnostics.len();
            self.show_notice(&format!("Ghostty config: {first} ({count} problem(s))"));
        }
        self.restart_watcher();
    }

    /// (Re)start watching every config file that can influence the result.
    pub(crate) fn restart_watcher(&self) {
        let extra = self.settings().config.ghostty_extra_config();
        let mut files = ghostty::config_files(extra.as_deref());
        files.push(Config::path());
        let watcher = watch::start(files, reload_all_configs);
        *self.watcher.borrow_mut() = watcher;
    }

    /// Show config problems found at start-up (SPEC §4.3.2b, §8.2.2): one notice, a
    /// Flaude config problem first, then a repaired theme name, then Ghostty's own
    /// diagnostics.
    pub(crate) fn announce_startup_problems(
        &self,
        ghostty_diagnostics: &[String],
        theme_notices: &[String],
    ) {
        let flaude_problem = self.settings().problems.first().cloned();
        if let Some(problem) = flaude_problem {
            self.show_notice(&problem);
        } else if let Some(first) = theme_notices.first() {
            self.show_notice(first);
        } else if let Some(first) = ghostty_diagnostics.first() {
            self.show_notice(&format!("Ghostty config: {first}"));
        }
    }
}
