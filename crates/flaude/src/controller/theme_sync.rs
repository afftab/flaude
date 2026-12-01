//! Keeping the theme, window and Ghostty colour scheme in sync with the config and system.

use super::Controller;
use super::platform::system_is_dark;
use crate::config::AppearanceMode;
use crate::ghostty;
use crate::theme;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAppearance, NSApplication};

impl Controller {
    /// RELOAD_CONFIG action: re-read every config file and apply it.
    pub(crate) fn reload_config(&self, _soft: bool) {
        self.reload_everything();
    }

    /// Recompute the theme from the active config; observers update only if it changed.
    pub(crate) fn apply_theme(&self) {
        let extra = self.settings().config.ghostty_extra_config();
        let inputs = self
            .ghostty
            .with_config(|config| config.view().theme_inputs(extra.as_deref()));
        self.install_theme(inputs);
    }

    /// CONFIG_CHANGE: libghostty applied a new config (e.g. after a light/dark switch resolved
    /// a conditional theme). Read the colours straight from the config it hands us.
    pub(crate) fn on_config_change(&self, raw: usize) {
        let extra = self.settings().config.ghostty_extra_config();
        // SAFETY: `raw` is the finalized config libghostty passed to this callback; it is only
        // read here, synchronously, before the callback returns.
        let view = unsafe { ghostty::ConfigView::from_raw(raw as *mut std::os::raw::c_void) };
        self.install_theme(view.theme_inputs(extra.as_deref()));
    }

    fn install_theme(&self, inputs: theme::ThemeInputs) {
        tracing::debug!("theme inputs: {inputs:?}");
        theme::set(inputs);
        self.window
            .set_terminal_padding(theme::terminal_padding_y());
        // The header's hue dot holds the hue it was last given: after a theme change (or a
        // `tab_colors` toggle) it must take the new theme's hue for the active tab.
        self.refresh_active_chrome();
    }

    /// Re-derive the window chrome of the active tab (title, header hue dot, banner).
    pub(crate) fn refresh_active_chrome(&self) {
        if let Some(id) = self.active_id() {
            self.refresh_chrome(id);
        }
    }

    /// Tell the window how tall a terminal row is so it can align the first row with the
    /// first tab (SPEC §3.7.4). Called after surfaces are created and when the font changes.
    pub fn sync_terminal_metrics(&self) {
        let Some(surface) = self.active_surface() else {
            return;
        };
        let scale = self.window.window.backingScaleFactor();
        let height_points = surface.cell_height_px() / scale;
        if height_points > 0.0 {
            self.window.set_terminal_line_height(height_points);
        }
    }

    /// The system switched between light and dark (SPEC §3.6.2): re-apply the configured
    /// mode, which tells Ghostty; the theme follows when it reports the resolved config
    /// back (CONFIG_CHANGE).
    pub fn on_appearance_changed(&self) {
        self.apply_appearance();
    }

    /// Resolve the app config for the scheme `apply_appearance` pushed (SPEC §3.14.3).
    /// libghostty applies a scheme change to the app config only on its next reload; a
    /// surface created before that reload replays the old resolution onto the new state,
    /// and a replay drops the surface's environment — the shell would start without our
    /// `FLAUDE*` variables. Boot calls this right after `apply_appearance`, before any
    /// surface exists, so restored and newly opened tabs keep their shell environment.
    pub(crate) fn resolve_scheme_config(&self) {
        let extra = self.settings().config.ghostty_extra_config();
        let (themes, _notices) = crate::themes::resolved_themes_reported(
            &self.settings().config.appearance,
            extra.as_deref(),
        );
        let config = ghostty::Config::load(extra.as_deref(), &themes);
        self.ghostty.update_config(config);
    }

    /// Apply `[appearance] mode` (SPEC §3.14.3): `NSApp.appearance` stays unset for System
    /// (macOS decides) and is forced to aqua/darkAqua otherwise; Ghostty's colour scheme —
    /// and every surface — always follows the effective choice, so a `light:`/`dark:` theme
    /// pair resolves and the tokens recompute when libghostty reports the new config.
    pub fn apply_appearance(&self) {
        set_app_appearance(self.mtm, self.settings().config.appearance.mode());
        let dark = self.effective_scheme();
        self.ghostty.set_color_scheme(dark);
        for runtime in self.runtimes.borrow().values() {
            runtime.set_color_scheme(dark);
        }
    }

    /// The colour scheme every Ghostty surface must use right now (SPEC §3.14.3): forced
    /// Light/Dark wins over the system, which only System mode follows. The single place
    /// that reads the macOS appearance for colouring; new surfaces (created after the last
    /// `apply_appearance`) take this path too.
    pub(crate) fn effective_scheme(&self) -> bool {
        let mode = self.settings().config.appearance.mode();
        effective_dark(self.mtm, mode)
    }
}

/// `NSApp.appearance`: `None` lets macOS decide; Light/Dark force aqua/darkAqua.
fn set_app_appearance(mtm: MainThreadMarker, mode: AppearanceMode) {
    let name = match mode {
        AppearanceMode::System => None,
        AppearanceMode::Light => Some("NSAppearanceNameAqua"),
        AppearanceMode::Dark => Some("NSAppearanceNameDarkAqua"),
    };
    let appearance = name.and_then(|name| {
        NSAppearance::appearanceNamed(&objc2_foundation::NSString::from_str(name))
    });
    NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
}

/// The dark/light answer for Ghostty under `mode`; `system_dark` is the system's current
/// choice, which only the System mode follows.
pub fn resolved_dark(mode: AppearanceMode, system_dark: bool) -> bool {
    match mode {
        AppearanceMode::System => system_dark,
        AppearanceMode::Light => false,
        AppearanceMode::Dark => true,
    }
}

/// The dark/light answer for Ghostty under `mode`.
pub fn effective_dark(mtm: MainThreadMarker, mode: AppearanceMode) -> bool {
    resolved_dark(mode, system_is_dark(mtm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_theme_spec;
    use crate::themes::resolve_themes;

    #[test]
    fn system_mode_follows_the_system_choice() {
        assert!(resolved_dark(AppearanceMode::System, true));
        assert!(!resolved_dark(AppearanceMode::System, false));
    }

    #[test]
    fn forced_modes_ignore_the_system_choice() {
        assert!(!resolved_dark(AppearanceMode::Light, true));
        assert!(resolved_dark(AppearanceMode::Dark, false));
    }

    /// The switching matrix, pair half (SPEC §3.14.3): every Ghostty `theme` kind x
    /// configured-override combination with a hand-written expected pair.
    #[test]
    fn every_theme_kind_resolves_per_the_override_combos() {
        let known: Vec<String> = ["Catppuccin Latte", "Catppuccin Mocha", "Catppuccin Frappe"]
            .map(str::to_string)
            .to_vec();
        let (latte, mocha, frappe) = ("Catppuccin Latte", "Catppuccin Mocha", "Catppuccin Frappe");
        // Override combos: (configured light, configured dark), in a fixed order.
        let overrides: [(Option<&str>, Option<&str>); 4] = [
            (None, None),
            (Some(frappe), None),
            (None, Some(latte)),
            (Some(frappe), Some(latte)),
        ];
        // Ghostty kinds: (label, spec, expected light per combo, expected dark per combo).
        let kinds: [(&str, &str, [&str; 4], [&str; 4]); 5] = [
            (
                "no theme",
                "",
                [latte, frappe, latte, frappe],
                [mocha, mocha, latte, latte],
            ),
            (
                "single theme",
                "Catppuccin Mocha",
                [latte, frappe, latte, frappe],
                [mocha, mocha, latte, latte],
            ),
            (
                "identical pair",
                "light:Catppuccin Mocha,dark:CATPPUCCIN MOCHA",
                [latte, frappe, latte, frappe],
                [mocha, mocha, latte, latte],
            ),
            (
                "distinct pair",
                "light:Catppuccin Latte,dark:Catppuccin Frappe",
                [latte, frappe, latte, frappe],
                [frappe, frappe, latte, latte],
            ),
            (
                "unknown name",
                "Mystery Theme",
                [latte, frappe, latte, frappe],
                [mocha, mocha, latte, latte],
            ),
        ];
        for (kind_label, spec, expected_light, expected_dark) in kinds {
            let user = parse_theme_spec(spec);
            for (combo, (configured_light, configured_dark)) in overrides.iter().enumerate() {
                let pair = resolve_themes(
                    configured_light.as_deref(),
                    configured_dark.as_deref(),
                    (user.0.as_deref(), user.1.as_deref()),
                    &known,
                );
                assert_eq!(
                    (pair.light.as_str(), pair.dark.as_str()),
                    (expected_light[combo], expected_dark[combo]),
                    "kind {kind_label:?} with light {configured_light:?} / dark {configured_dark:?}"
                );
            }
        }
    }

    /// The switching matrix, active-side half (SPEC §3.6.2): every mode x system
    /// appearance decides which side of a resolved pair is live.
    #[test]
    fn the_active_side_follows_mode_not_the_pair() {
        let known: Vec<String> = ["Catppuccin Latte", "Catppuccin Mocha"]
            .map(str::to_string)
            .to_vec();
        let user = parse_theme_spec("light:Catppuccin Latte,dark:Catppuccin Mocha");
        let pair = resolve_themes(None, None, (user.0.as_deref(), user.1.as_deref()), &known);
        let cases = [
            (AppearanceMode::System, true, true),
            (AppearanceMode::System, false, false),
            (AppearanceMode::Light, true, false),
            (AppearanceMode::Light, false, false),
            (AppearanceMode::Dark, true, true),
            (AppearanceMode::Dark, false, true),
        ];
        for (mode, system_dark, want_dark) in cases {
            let active_dark = resolved_dark(mode, system_dark);
            assert_eq!(
                active_dark, want_dark,
                "mode {mode:?} system_dark {system_dark}"
            );
            let active = if active_dark { &pair.dark } else { &pair.light };
            let expected = if active_dark {
                "Catppuccin Mocha"
            } else {
                "Catppuccin Latte"
            };
            assert_eq!(active, expected, "mode {mode:?} system_dark {system_dark}");
        }
    }
}
