//! `Controller::activate`: the single code path that switches the visible tab (SPEC §7.1.3d).

use super::{Controller, TabRuntime};
use crate::tabs::TabId;
use objc2_app_kit::NSWindowOcclusionState;

impl Controller {
    /// Make `id` the visible tab. Always runs the same steps in the same order, and is
    /// idempotent: visibility, occlusion, focus, first responder, window title, selected row.
    pub fn activate(&self, id: TabId) {
        tracing::debug!("activate {id}");
        let Some(runtime) = self.runtime(id) else {
            return;
        };
        let previous = self.active_id();
        if let Some(previous) = previous.filter(|previous| *previous != id) {
            self.hide_tab(previous);
        }
        self.show_tab(&runtime);
        self.focus_tab(&runtime);
        self.refresh_chrome(id);
        // The `Activated` event is what moves the sidebar's selected row. Everything that
        // reads the active tab follows the select: the find pill and the terminal metrics
        // mirror the NEW tab's search state and cell height (not the previous tab's), and
        // secure input applies to the tab in front only — the switch itself re-derives it
        // (the remembered requests are never changed by a switch, SPEC §4.5).
        self.store.update(|store| store.select(id));
        self.sync_terminal_metrics();
        self.sync_find_pill();
        self.apply_secure_input();
        self.signals_on_activate(id);
        self.sync_job_viewer(id);
        // Activation is a detection trigger (SPEC §3.10.2) and a directory refresh: the
        // tab may have changed directory while it was in the background.
        super::with_controller(|controller| controller.refresh_cwd(id));
        super::with_controller(|controller| controller.detect_trigger(id));
    }

    /// Hide a tab's view and tell libghostty it is occluded and unfocused.
    pub(crate) fn hide_tab(&self, id: TabId) {
        let Some(runtime) = self.runtime(id) else {
            return;
        };
        let view = runtime.view();
        view.setHidden(true);
        view.set_focused(false);
        if let Some(surface) = runtime.handle() {
            surface.set_occlusion(false);
        }
    }

    pub(crate) fn show_tab(&self, runtime: &TabRuntime) {
        let view = runtime.view();
        view.setHidden(false);
        if let Some(surface) = runtime.handle() {
            surface.set_occlusion(self.window_is_visible());
        }
        view.sync_geometry();
    }

    pub(crate) fn focus_tab(&self, runtime: &TabRuntime) {
        let view = runtime.view();
        self.window.window.makeFirstResponder(Some(&view));
    }

    /// Focus the active tab's terminal (menu item; SPEC §6.1).
    pub fn focus_terminal(&self) {
        if let Some(runtime) = self.active_runtime() {
            self.focus_tab(&runtime);
        }
    }

    fn window_is_visible(&self) -> bool {
        // Debug aid: screenshots of a window on another Space need rendering to continue.
        #[cfg(debug_assertions)]
        if std::env::var_os("FLAUDE_DEBUG_RENDER").is_some() {
            return true;
        }
        let state = self.window.window.occlusionState();
        state.contains(NSWindowOcclusionState::Visible)
    }

    /// Window title, header title, exit banner and link preview follow the active tab
    /// (SPEC §3.2.5: the header shows the active tab's resolved display title).
    pub(crate) fn refresh_chrome(&self, id: TabId) {
        let (title, exited, slot) = self.store.read(|store| match store.get(id) {
            Some(tab) => (Some(tab.title().to_string()), tab.exited, tab.color.slot),
            None => (None, None, 0),
        });
        let hue = super::header_hue(slot);
        self.window.set_title(title.as_deref().unwrap_or("Flaude"));
        self.window.set_header_title(title.as_deref(), hue);
        self.window.set_link(None);
        match exited {
            Some(code) => {
                let text = format!("Process exited (code {code})");
                self.window.show_banner(Some(&text));
            }
            None => self.window.show_banner(None),
        }
    }

    /// The window lost or gained key status: focus follows the first responder.
    pub fn window_key_changed(&self, is_key: bool) {
        self.window.sidebar.set_window_key(is_key);
        self.window.layout_traffic_lights();
        if is_key {
            self.clear_active_notification();
        }
        let Some(runtime) = self.active_runtime() else {
            return;
        };
        let view = runtime.view();
        let holds_focus = is_key && view.is_first_responder_in_window();
        view.set_focused(holds_focus);
    }

    /// The window moved to another screen: refresh scale and display id of every view.
    pub fn screen_changed(&self) {
        for runtime in self.runtimes.borrow().values() {
            runtime.view().sync_geometry();
        }
    }
    /// The main window's occlusion changed: push the new visibility to the active surface.
    pub fn occlusion_changed(&self) {
        let visible = self.window_is_visible();
        if let Some(surface) = self.active_surface() {
            surface.set_occlusion(visible);
        }
    }
}
