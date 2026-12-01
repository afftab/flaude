//! Applying `config.toml` (SPEC §8.2) to the running app.

use super::Controller;
use crate::config::{self, Config};
use crate::keybinds::Keybinds;
use crate::theme::{self, Layout};
use std::rc::Rc;

/// The Flaude config plus everything derived from it.
pub struct Settings {
    pub config: Config,
    pub keybinds: Keybinds,
    /// Problems to tell the user about: config errors and unusable keybinds.
    pub problems: Vec<String>,
    /// The parse error behind a disabled settings window (`None` = the file is usable).
    pub config_error: Option<String>,
}

impl Settings {
    pub fn new(loaded: config::Loaded) -> Settings {
        let keybinds = Keybinds::resolve(&loaded.config.keybinds);
        let config_error = loaded.error.clone();
        let mut problems: Vec<String> = loaded.error.into_iter().collect();
        problems.extend(loaded.notices);
        problems.extend(keybinds.problems.iter().cloned());
        Settings {
            config: loaded.config,
            keybinds,
            problems,
            config_error,
        }
    }

    /// The sidebar presentation options these settings select.
    pub fn layout(&self) -> Layout {
        Layout {
            compact: self.config.sidebar.compact,
            show_path: self.config.sidebar.show_cwd,
            vibrancy: self.config.sidebar.vibrancy,
            agent_activity: self.config.sidebar.agent_activity,
            show_subagents: self.config.sidebar.show_subagents,
            tab_colors: self.config.sidebar.tab_colors,
        }
    }
}

impl Controller {
    pub fn settings(&self) -> Rc<Settings> {
        self.settings.borrow().clone()
    }

    /// Switch to new settings: layout options, menu shortcuts, a notice for problems, agent
    /// detection switched on or off live (SPEC §3.10.5) and the title hint likewise
    /// (SPEC §3.13.1).
    pub(crate) fn apply_settings(&self, settings: Settings) {
        let was_detecting = self.settings().config.sidebar.detect_agents;
        let was_hinting = self.settings().config.sidebar.title_status;
        let was_installing = self.settings().config.general.install_hooks;
        let now_installing = settings.config.general.install_hooks;
        let now_detecting = settings.config.sidebar.detect_agents;
        let now_hinting = settings.config.sidebar.title_status;
        let width_before = self.settings().config.sidebar.width;
        let width_now = settings.config.sidebar.width;
        theme::set_layout(settings.layout());
        crate::menu::install(self.mtm, &self.delegate, &settings.keybinds);
        // The new menu is built from the keybinds; its pin entry names the active tab.
        self.sync_pin_menu();
        let problems = settings.problems.clone();
        *self.settings.borrow_mut() = Rc::new(settings);
        self.apply_appearance();
        if width_before != width_now {
            self.window.set_sidebar_width(width_now);
        }
        crate::settings_window::on_settings_applied(self.settings.borrow().clone());
        if was_detecting && !now_detecting {
            self.detect_disable_all();
        }
        if !was_detecting && now_detecting {
            super::with_controller(|controller| controller.detect_enable_all());
        }
        if !was_installing && now_installing {
            self.ensure_agent_hooks();
        }
        if was_hinting != now_hinting {
            self.sync_all_agent_displays();
        }
        if let Some(first) = problems.first() {
            self.show_notice(first);
        }
    }

    /// A Settings control could not be written (read-only file, full disk): put every
    /// control back to the stored values, so none lies about the config, and say why
    /// (SPEC §3.14.5).
    pub(crate) fn settings_write_failed(&self, reason: &str) {
        crate::settings_window::resync(self.settings.borrow().clone());
        self.show_notice(&format!("Could not save the setting: {reason}"));
    }
}
