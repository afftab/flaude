//! Target/action glue for the Settings controls (SPEC §3.14.2) and the pure mapping from
//! control identity + value to the config edit it writes.
//!
//! One mediator object receives every control's action, resolves the control's stable
//! accessibility identifier, and writes the matching key through the comment-preserving
//! writer — immediately, with no Apply button.

use crate::config::AppearanceMode;
use crate::config_edit::{self, Edit, Value};
use crate::controller;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadOnly, Message, define_class};
use objc2_app_kit::{NSControl, NSPopUpButton, NSSegmentedControl};
use objc2_foundation::{NSObject, NSObjectProtocol};

/// Stable accessibility identifiers: `settings.<key>` (the input driver targets these).
/// The trimmed window of SPEC §3.14.2 has these controls only; everything else stays
/// config-only.
pub mod id {
    pub const WINDOW: &str = "settings.window";
    pub const MODE: &str = "settings.mode";
    pub const LIGHT_THEME: &str = "settings.light_theme";
    pub const DARK_THEME: &str = "settings.dark_theme";
    pub const COMPACT: &str = "settings.compact";
    pub const SHOW_PATH: &str = "settings.show_path";
    pub const TAB_COLORS: &str = "settings.tab_colors";
    pub const RESTORE_TABS: &str = "settings.restore_tabs";
    pub const CONFIRM_CLOSE_BUSY: &str = "settings.confirm_close_busy";
    pub const NOTIFICATIONS_ENABLED: &str = "settings.notifications_enabled";
    pub const INSTALL_HOOKS: &str = "settings.install_hooks";
    pub const AGENT_SETUP: &str = "settings.agent_setup";
    pub const OPEN_CONFIG: &str = "settings.open_config";
}

/// The `settings.*` switches and the key each one writes.
fn switch_edit(identifier: &str, on: bool) -> Option<Edit> {
    let edit = |table: &'static str, key: &'static str| {
        Some(Edit {
            table,
            key,
            value: Value::Bool(on),
        })
    };
    match identifier {
        id::COMPACT => edit("sidebar", "compact"),
        id::SHOW_PATH => edit("sidebar", "show_cwd"),
        id::TAB_COLORS => edit("sidebar", "tab_colors"),
        id::RESTORE_TABS => edit("general", "restore_tabs"),
        id::CONFIRM_CLOSE_BUSY => edit("general", "confirm_close_busy"),
        id::NOTIFICATIONS_ENABLED => edit("notifications", "enabled"),
        id::INSTALL_HOOKS => edit("general", "install_hooks"),
        _ => None,
    }
}

/// Segment index of the mode control, in display order System / Light / Dark.
pub fn mode_segment(mode: AppearanceMode) -> isize {
    match mode {
        AppearanceMode::System => 0,
        AppearanceMode::Light => 1,
        AppearanceMode::Dark => 2,
    }
}

/// The mode a mode-segment index stands for.
pub fn segment_mode(index: isize) -> AppearanceMode {
    match index {
        1 => AppearanceMode::Light,
        2 => AppearanceMode::Dark,
        _ => AppearanceMode::System,
    }
}

/// The theme pop-ups write the `[appearance]` name keys (SPEC §3.14.4: choosing writes
/// only that side's key).
fn theme_edit(identifier: &str, title: &str) -> Option<Edit> {
    let key = match identifier {
        id::LIGHT_THEME => "light_theme",
        id::DARK_THEME => "dark_theme",
        _ => return None,
    };
    Some(Edit {
        table: "appearance",
        key,
        value: Value::text(title),
    })
}

pub struct MediatorIvars;

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeSettingsMediator"]
    #[ivars = MediatorIvars]
    pub struct Mediator;

    impl Mediator {
        /// Any `NSSwitch`: write the matching bool.
        #[unsafe(method(switchChanged:))]
        fn switch_changed(&self, sender: Option<&AnyObject>) {
            let Some((control, identifier)) = control_identifier(sender) else {
                return;
            };
            // NSSwitch sits under NSControl in this SDK (not NSButton): on = intValue 1.
            let on = control.intValue() == 1;
            if let Some(edit) = switch_edit(&identifier, on) {
                apply_write(&[edit]);
            }
        }

        /// The Appearance mode segment: write the mode, then reload the config from the
        /// file just written so the new mode applies at once (re-applying the current
        /// settings here would re-apply the OLD mode; the watcher's reload came 300 ms later).
        #[unsafe(method(segmentChanged:))]
        fn segment_changed(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender.and_then(|s| s.downcast_ref::<NSSegmentedControl>()) else {
                return;
            };
            let mode = segment_mode(sender.selectedSegment());
            apply_write(&[Edit {
                table: "appearance",
                key: "mode",
                value: Value::text(mode.as_config()),
            }]);
        }

        /// Any `NSPopUpButton`: only the theme pop-ups exist any more. The theme applies
        /// at once through the reload (the override layer is rebuilt from the new pair).
        #[unsafe(method(popupChanged:))]
        fn popup_changed(&self, sender: Option<&AnyObject>) {
            let Some(popup) = sender.and_then(|s| s.downcast_ref::<NSPopUpButton>()) else {
                return;
            };
            let identifier = identifier_of(popup);
            let title = popup
                .selectedItem()
                .map(|item| item.title().to_string())
                .unwrap_or_default();
            if let Some(edit) = theme_edit(&identifier, &title) {
                apply_write(&[edit]);
            }
        }

        /// The main window is closing: hide Settings so the app cannot linger with only
        /// this auxiliary window left.
        #[unsafe(method(mainWindowWillClose:))]
        fn main_window_will_close(&self, _notification: &objc2_foundation::NSNotification) {
            super::close();
        }

        /// The section buttons (agent setup, files, activity).
        #[unsafe(method(buttonClicked:))]
        fn button_clicked(&self, sender: Option<&AnyObject>) {
            let Some((_, identifier)) = control_identifier(sender) else {
                return;
            };
            match identifier.as_str() {
                id::AGENT_SETUP => controller::with_controller(|c| c.show_agent_setup()),
                id::OPEN_CONFIG => open_config_file(),
                _ => {}
            }
        }
    }

    unsafe impl NSObjectProtocol for Mediator {}
);

impl Mediator {
    pub fn new(mtm: objc2::MainThreadMarker) -> Retained<Mediator> {
        let this = mtm.alloc::<Mediator>().set_ivars(MediatorIvars);
        unsafe { objc2::msg_send![super(this), init] }
    }
}

/// Identifier of the control that sent an action (also used for buttons).
fn control_identifier(sender: Option<&AnyObject>) -> Option<(Retained<NSControl>, String)> {
    let control = sender.and_then(|s| s.downcast_ref::<NSControl>())?.retain();
    let identifier = identifier_of(&*control);
    Some((control, identifier))
}

fn identifier_of<T>(control: &T) -> String
where
    T: objc2_app_kit::NSUserInterfaceItemIdentification + Message,
{
    control
        .identifier()
        .map(|id| id.to_string())
        .unwrap_or_default()
}

/// Write the edits to `config.toml`; `Err` says why nothing was written. Nothing is
/// written while the config is invalid (the controls are disabled then anyway).
fn write_edits(edits: &[Edit]) -> Result<(), String> {
    let invalid = controller::controller().and_then(|c| c.settings().config_error.clone());
    if let Some(error) = invalid {
        tracing::warn!("settings: not writing, config.toml is invalid: {error}");
        return Err(format!("config.toml is invalid: {error}"));
    }
    config_edit::apply_edits(&crate::config::Config::path(), edits)
        .map_err(|error| format!("could not write config.toml: {error}"))?;
    Ok(())
}

/// Write, then reload everything from the file so the change applies at once (SPEC
/// §3.14.5: no Apply button); a failed write puts the controls back and says why. The
/// reload also restarts the file watcher, so the first write on a fresh install (which
/// creates the config directory the watcher could not watch yet) is seen from then on.
fn apply_write(edits: &[Edit]) {
    if let Err(reason) = write_edits(edits) {
        report_write_failure(&reason);
        return;
    }
    controller::with_controller(|c| c.reload_config(false));
}

/// A failed write must not leave the control lying: put every control back to the stored
/// values and show the reason in the notice pill.
fn report_write_failure(reason: &str) {
    controller::with_controller(|c| c.settings_write_failed(reason));
}

/// Open `config.toml` itself (not the Ghostty config) with the default editor. On a fresh
/// install nothing would open (LaunchServices has no file), so a missing file is created
/// from the commented template first; a file that cannot be created says so in a notice.
fn open_config_file() {
    let path = crate::config::Config::path();
    if let Err(error) = crate::config::Config::ensure_exists(&path) {
        tracing::warn!("settings: cannot create {}: {error}", path.display());
        controller::with_controller(|c| {
            c.show_notice(&format!("Could not create {}: {error}", path.display()));
        });
        return;
    }
    controller::open_local_file(&path);
}

/// Set the standard action/target pair of a control to a mediator selector.
pub fn wire(mediator: &Mediator, control: &NSControl, selector: objc2::runtime::Sel) {
    // SAFETY: the mediator is kept alive by the window for the process lifetime and
    // implements the selectors used here.
    unsafe {
        control.setTarget(Some(mediator));
        control.setAction(Some(selector));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_map_to_their_keys() {
        let edit = switch_edit(id::COMPACT, true).unwrap();
        assert_eq!((edit.table, edit.key), ("sidebar", "compact"));
        assert_eq!(edit.value, Value::Bool(true));
        let edit = switch_edit(id::NOTIFICATIONS_ENABLED, true).unwrap();
        assert_eq!((edit.table, edit.key), ("notifications", "enabled"));
        assert!(switch_edit("settings.unknown", true).is_none());
    }

    #[test]
    fn mode_round_trips_through_segment_indexes() {
        for mode in [
            AppearanceMode::System,
            AppearanceMode::Light,
            AppearanceMode::Dark,
        ] {
            assert_eq!(segment_mode(mode_segment(mode)), mode);
        }
        assert_eq!(mode_segment(AppearanceMode::Dark), 2);
    }

    #[test]
    fn theme_popups_write_the_name_keys() {
        let edit = theme_edit(id::LIGHT_THEME, "Catppuccin Latte").unwrap();
        assert_eq!((edit.table, edit.key), ("appearance", "light_theme"));
        assert_eq!(edit.value, Value::text("Catppuccin Latte"));
        assert!(theme_edit(id::MODE, "x").is_none());
    }
}
