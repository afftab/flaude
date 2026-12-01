//! The Settings window object: NSWindow assembly, showing/hiding, refresh from settings.

use super::controls::Mediator;
use super::state::Snapshot;
use super::view::{Controls, WIDTH};
use crate::controller::Settings;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSRect, NSSize, NSString};
use std::cell::RefCell;
use std::rc::Rc;

/// The window title (also what `target-window Settings` looks for).
pub const TITLE: &str = "Settings";

pub struct SettingsWindow {
    pub window: Retained<NSWindow>,
    controls: Controls,
    mediator: Retained<Mediator>,
    /// The last snapshot applied, to skip no-op refreshes. `None` until the first one.
    applied: RefCell<Option<Snapshot>>,
}

impl SettingsWindow {
    /// Create the window and its content (hidden until [`SettingsWindow::show`]).
    pub fn new(mtm: MainThreadMarker) -> Rc<SettingsWindow> {
        let mediator = Mediator::new(mtm);
        let themes = crate::themes::catalogue();
        let controls = Controls::build(mtm, &mediator, &themes);
        let window = build_window(mtm);
        // Height from content (SPEC §3.14.2): the trimmed column is short enough that the
        // whole window fits on screen without scrolling. The size comes first:
        // setContentView resizes the view to the content rect.
        window.setContentSize(NSSize::new(WIDTH, controls.content_height()));
        window.setContentView(Some(controls.content_view()));
        window.setInitialFirstResponder(Some(controls.content_view()));
        window.center();
        let settings_window = Rc::new(SettingsWindow {
            window,
            controls,
            mediator,
            applied: RefCell::new(None),
        });
        settings_window.controls.apply_theme();
        settings_window.apply_window_theme();
        settings_window
    }

    /// Show (first open) or focus (already open) the one window (SPEC §3.14.1). The
    /// theme catalogue is read again every time (a theme installed since the last open is
    /// offered) and the controls are brought in line with the stored values.
    pub fn show(&self) {
        self.controls.set_theme_items(&crate::themes::catalogue());
        crate::controller::with_controller(|c| self.resync(&c.settings()));
        self.window.makeKeyAndOrderFront(None);
        // Plain-key handlers (Esc) ride the responder chain; make sure the column owns it
        // even when the window could not become key (test launches never activate the app).
        self.controls.make_first_responder(&self.window);
    }

    pub fn close(&self) {
        self.window.orderOut(None);
    }

    /// Reflect `settings` in every control without firing any action. The snapshot
    /// carries the resolved theme pair, so a changed Ghostty theme also refreshes the
    /// pop-ups (SPEC §3.14.5: the window reflects the reloaded value). A hidden window
    /// skips the theme rescan; `show` refreshes before it appears.
    pub fn refresh(&self, settings: &Settings) {
        if !self.window.isVisible() {
            return;
        }
        let snapshot = Snapshot::from_settings(settings, &self.resolved(settings));
        if self.applied.borrow().as_ref() == Some(&snapshot) {
            return;
        }
        self.controls.refresh(&snapshot);
        *self.applied.borrow_mut() = Some(snapshot);
    }

    /// Like [`refresh`](Self::refresh), but even when the snapshot did not change: a
    /// failed write left a control showing a value the config never got.
    pub fn resync(&self, settings: &Settings) {
        let snapshot = Snapshot::from_settings(settings, &self.resolved(settings));
        self.controls.refresh(&snapshot);
        *self.applied.borrow_mut() = Some(snapshot);
    }

    /// The resolved light/dark pair (SPEC §3.14.3) for the pop-ups' prefill.
    fn resolved(&self, settings: &Settings) -> crate::themes::ResolvedThemes {
        let extra = settings.config.ghostty_extra_config();
        crate::themes::resolved_themes(&settings.config.appearance, extra.as_deref())
    }

    /// Window background and forced appearance follow the theme (SPEC §3.14.1).
    fn apply_window_theme(&self) {
        let theme = crate::theme::current();
        self.window
            .setBackgroundColor(Some(&theme.surface_terminal.ns()));
        self.window.setOpaque(true);
        let name = if theme.dark {
            "NSAppearanceNameDarkAqua"
        } else {
            "NSAppearanceNameAqua"
        };
        let appearance = NSAppearance::appearanceNamed(&NSString::from_str(name));
        self.window.setAppearance(appearance.as_deref());
    }

    /// Theme change: recolour the window and every label.
    pub fn apply_theme(&self) {
        self.apply_window_theme();
        self.controls.apply_theme();
    }

    /// The mediator, for the main-window-will-close observer.
    pub fn mediator(&self) -> &Mediator {
        &self.mediator
    }
}

/// Titled, closable, fixed-size; transparent titlebar over the full-size content.
fn build_window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::FullSizeContentView;
    // SAFETY: standard NSWindow initialiser on the main thread.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::ZERO,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: required when a window is created outside a window controller.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitlebarAppearsTransparent(true);
    window.setTitle(&NSString::from_str(TITLE));
    window.setHidesOnDeactivate(false);
    window
}
