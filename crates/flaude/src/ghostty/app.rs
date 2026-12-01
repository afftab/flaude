//! `ghostty_app_t` wrapper (SPEC §4.3.3).

use super::{Config, callbacks};
use ghostty_sys as sys;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// The app handle, published so the wakeup callback (any thread) can reach it
/// after hopping to the main queue.
static APP_PTR: AtomicPtr<std::os::raw::c_void> = AtomicPtr::new(std::ptr::null_mut());
static TICK_PENDING: AtomicBool = AtomicBool::new(false);

pub struct App {
    raw: sys::ghostty_app_t,
    config: std::cell::RefCell<Config>,
}

impl App {
    pub fn new(config: Config) -> Result<App, String> {
        let runtime = sys::ghostty_runtime_config_s {
            userdata: std::ptr::null_mut(),
            supports_selection_clipboard: false,
            wakeup_cb: Some(callbacks::wakeup_cb),
            action_cb: Some(callbacks::action_cb),
            read_clipboard_cb: Some(callbacks::read_clipboard_cb),
            confirm_read_clipboard_cb: Some(callbacks::confirm_read_clipboard_cb),
            write_clipboard_cb: Some(callbacks::write_clipboard_cb),
            close_surface_cb: Some(callbacks::close_surface_cb),
        };
        // SAFETY: `runtime` and the config are valid for the call; libghostty copies both.
        let raw = unsafe { sys::ghostty_app_new(&runtime, config.raw()) };
        if raw.is_null() {
            return Err("ghostty_app_new returned NULL".into());
        }
        APP_PTR.store(raw, Ordering::SeqCst);
        Ok(App {
            raw,
            config: std::cell::RefCell::new(config),
        })
    }

    pub fn raw(&self) -> sys::ghostty_app_t {
        self.raw
    }

    /// Run `f` with the currently active config.
    pub fn with_config<R>(&self, f: impl FnOnce(&Config) -> R) -> R {
        f(&self.config.borrow())
    }

    pub fn set_focus(&self, focused: bool) {
        // SAFETY: main thread, valid app.
        unsafe { sys::ghostty_app_set_focus(self.raw, focused) };
    }

    pub fn keyboard_changed(&self) {
        // SAFETY: main thread, valid app.
        unsafe { sys::ghostty_app_keyboard_changed(self.raw) };
    }

    pub fn needs_confirm_quit(&self) -> bool {
        // SAFETY: main thread, valid app.
        unsafe { sys::ghostty_app_needs_confirm_quit(self.raw) }
    }

    pub fn set_color_scheme(&self, dark: bool) {
        let scheme = if dark {
            sys::GHOSTTY_COLOR_SCHEME_DARK
        } else {
            sys::GHOSTTY_COLOR_SCHEME_LIGHT
        };
        // SAFETY: main thread, valid app.
        unsafe { sys::ghostty_app_set_color_scheme(self.raw, scheme) };
    }

    /// Replace the app's config (the previous one is kept alive by libghostty as needed).
    pub fn update_config(&self, config: Config) {
        // SAFETY: main thread; libghostty clones the config. No RefCell borrow is held here
        // because this call can re-enter our action callback.
        unsafe { sys::ghostty_app_update_config(self.raw, config.raw()) };
        *self.config.borrow_mut() = config;
    }

    /// Path of the user's primary Ghostty config file (for "open config").
    pub fn config_path() -> String {
        // SAFETY: returns an owned ghostty_string_s which `take_string` frees.
        unsafe { super::take_string(sys::ghostty_config_open_path()) }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        APP_PTR.store(std::ptr::null_mut(), Ordering::SeqCst);
        // SAFETY: we own the app; all surfaces were freed before this point.
        unsafe { sys::ghostty_app_free(self.raw) };
    }
}

/// Wakeup handling: coalesce, then tick on the main queue.
pub(super) fn schedule_tick() {
    if TICK_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    dispatch2::DispatchQueue::main().exec_async(|| {
        TICK_PENDING.store(false, Ordering::SeqCst);
        let app = APP_PTR.load(Ordering::SeqCst);
        if !app.is_null() {
            // SAFETY: executed on the main thread; APP_PTR is cleared before the app is freed.
            unsafe { sys::ghostty_app_tick(app) };
        }
    });
}
