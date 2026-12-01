//! The values the Settings window shows, as one plain snapshot of [`Settings`].
//!
//! A copy keeps the view code free of controller access while refreshing, and makes the
//! "reflect the reloaded value" behaviour of SPEC §3.14.5 a pure diff away.

use crate::config::{AppearanceMode, Config};
use crate::controller::Settings;

/// Every control's value in one struct (all cheap to copy). Only the trimmed window of
/// SPEC §3.14.2 appears here; the config-only keys never reach the view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub mode: Option<AppearanceMode>,
    /// The resolved theme names the pop-ups show (SPEC §3.14.3).
    pub light_theme: String,
    pub dark_theme: String,
    pub compact: bool,
    pub show_path: bool,
    pub tab_colors: bool,
    pub restore_tabs: bool,
    pub confirm_close_busy: bool,
    pub notifications_enabled: bool,
    pub install_hooks: bool,
    /// Some(parse error) → the controls are disabled and the file is never written.
    pub config_error: Option<String>,
}

impl Snapshot {
    pub fn from_settings(settings: &Settings, themes: &crate::themes::ResolvedThemes) -> Snapshot {
        Snapshot::from_config(&settings.config, settings.config_error.clone(), themes)
    }

    pub fn from_config(
        config: &Config,
        config_error: Option<String>,
        themes: &crate::themes::ResolvedThemes,
    ) -> Snapshot {
        let general = &config.general;
        let sidebar = &config.sidebar;
        let appearance = &config.appearance;
        let notifications = &config.notifications;
        Snapshot {
            mode: Some(appearance.mode()),
            light_theme: themes.light.clone(),
            dark_theme: themes.dark.clone(),
            compact: sidebar.compact,
            show_path: sidebar.show_cwd,
            tab_colors: sidebar.tab_colors,
            restore_tabs: general.restore_tabs,
            confirm_close_busy: general.confirm_close_busy,
            notifications_enabled: notifications.enabled,
            install_hooks: general.install_hooks,
            config_error,
        }
    }
}
