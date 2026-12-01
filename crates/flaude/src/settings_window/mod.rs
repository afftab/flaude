//! The Settings window (SPEC §3.14): one reused native window; every control writes
//! `config.toml` immediately through the comment-preserving writer.
//!
//! Opening: ⌘, (Flaude ▸ Settings…), the sidebar gear, and the gear's context menu. The
//! existing file watcher reloads the config after each write; [`on_settings_applied`]
//! mirrors the reloaded values back into the controls without firing their actions, so the
//! window never writes in a loop and never flickers.

mod controls;
mod state;
mod view;
mod window;

use crate::controller::{self, Settings};
use objc2::MainThreadMarker;
use objc2_app_kit::NSWindowWillCloseNotification;
use objc2_foundation::NSNotificationCenter;
use std::cell::RefCell;
use std::rc::Rc;
use window::SettingsWindow;

thread_local! {
    static WINDOW: RefCell<Option<Rc<SettingsWindow>>> = const { RefCell::new(None) };
}

/// Open (and focus) the one Settings window, creating it on first use.
pub fn open() {
    WINDOW.with(|slot| {
        if let Some(existing) = slot.borrow().clone() {
            existing.show();
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let window = SettingsWindow::new(mtm);
        observe_main_window_close(mtm, window.mediator());
        refresh_from_controller(&window);
        *slot.borrow_mut() = Some(window.clone());
        let weak = Rc::downgrade(&window);
        crate::theme::subscribe(move |_| {
            if let Some(window) = weak.upgrade() {
                window.apply_theme();
            }
        });
        window.show();
    });
}

/// Hide the window (called when the main window closes so the app cannot linger with only
/// Settings open).
pub fn close() {
    WINDOW.with(|slot| {
        if let Some(window) = slot.borrow().as_ref() {
            window.close();
        }
    });
}

/// Mirror re-applied settings into the controls (no actions fire; SPEC §3.14.5).
pub fn on_settings_applied(settings: Rc<Settings>) {
    WINDOW.with(|slot| {
        if let Some(window) = slot.borrow().as_ref() {
            window.refresh(&settings);
        }
    });
}

/// Force every control back to the stored values, even when the snapshot did not change:
/// a failed write left a control flipped (SPEC §3.14.5).
pub fn resync(settings: Rc<Settings>) {
    WINDOW.with(|slot| {
        if let Some(window) = slot.borrow().as_ref() {
            window.resync(&settings);
        }
    });
}

fn refresh_from_controller(window: &SettingsWindow) {
    controller::with_controller(|c| window.refresh(&c.settings()));
}

/// Close Settings when the main window closes (the app would otherwise stay alive with
/// only this auxiliary window, `applicationShouldTerminateAfterLastWindowClosed` aside).
fn observe_main_window_close(mtm: MainThreadMarker, mediator: &controls::Mediator) {
    let Some(main) = controller::controller().map(|c| c.window.window.clone()) else {
        return;
    };
    let _ = mtm;
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: an extern constant from AppKit, valid to read for the process lifetime.
    let name = unsafe { NSWindowWillCloseNotification };
    // SAFETY: the mediator lives for the process (kept by the settings window singleton)
    // and implements mainWindowWillClose:.
    unsafe {
        center.addObserver_selector_name_object(
            mediator,
            objc2::sel!(mainWindowWillClose:),
            Some(name),
            Some(&main),
        )
    }
}
