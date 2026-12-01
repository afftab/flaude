//! `NSApplication`, window and split-view delegate, plus the menu actions (SPEC §9, §6.5).
//!
//! Every method is a thin adapter: it resolves one user intent and calls the controller.

use crate::boot;
use crate::controller::{Controller, controller, open_config, with_controller};
use crate::theme;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::Cell;
use std::path::PathBuf;

#[derive(Default)]
pub struct DelegateIvars {
    booted: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeAppDelegate"]
    #[ivars = DelegateIvars]
    pub struct AppDelegate;

    impl AppDelegate {
        #[unsafe(method(newTab:))]
        fn new_tab(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| {
                c.new_tab(None, true);
            });
        }

        #[unsafe(method(newTabInDirectory:))]
        fn new_tab_in_directory(&self, _sender: Option<&AnyObject>) {
            let Some(path) = self.choose_directory() else { return };
            with_controller(|c| {
                c.new_tab(Some(path), true);
            });
        }

        #[unsafe(method(closeTab:))]
        fn close_tab(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.close_active_tab());
        }

        #[unsafe(method(restartTab:))]
        fn restart_tab(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.restart_active_if_exited());
        }

        #[unsafe(method(closeWindow:))]
        fn close_window(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.window.window.performClose(None));
        }

        /// ⌘⌥P: pin or unpin the active tab (SPEC §3.17.3).
        #[unsafe(method(pinTab:))]
        fn pin_tab(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.toggle_pin_active());
        }

        #[unsafe(method(renameTab:))]
        fn rename_tab(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.begin_rename_active());
        }

        #[unsafe(method(nextTab:))]
        fn next_tab(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.step_tab(1));
        }

        #[unsafe(method(previousTab:))]
        fn previous_tab(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.step_tab(-1));
        }

        #[unsafe(method(moveTabUp:))]
        fn move_tab_up(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.move_active_tab(-1));
        }

        #[unsafe(method(moveTabDown:))]
        fn move_tab_down(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.move_active_tab(1));
        }

        /// ⌘1…⌘9: the menu item's tag is the 1-based index; 9 means "last".
        #[unsafe(method(gotoTab:))]
        fn goto_tab(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else {
                return;
            };
            let number = item.tag().max(0) as usize;
            with_controller(|c| c.go_to_shortcut(number));
        }

        #[unsafe(method(toggleSidebar:))]
        fn toggle_sidebar(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.window.toggle_sidebar());
        }

        #[unsafe(method(clearScreen:))]
        fn clear_screen(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.run_binding("clear_screen"));
        }

        #[unsafe(method(increaseFontSize:))]
        fn increase_font_size(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.run_binding("increase_font_size:1"));
        }

        #[unsafe(method(decreaseFontSize:))]
        fn decrease_font_size(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.run_binding("decrease_font_size:1"));
        }

        #[unsafe(method(resetFontSize:))]
        fn reset_font_size(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.run_binding("reset_font_size"));
        }

        #[unsafe(method(find:))]
        fn find(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.begin_find());
        }

        #[unsafe(method(findNext:))]
        fn find_next(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.find_navigate(false));
        }

        #[unsafe(method(findPrevious:))]
        fn find_previous(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.find_navigate(true));
        }

        #[unsafe(method(jumpToNeedsInput:))]
        fn jump_to_needs_input(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.jump_to_needs_input());
        }

        #[unsafe(method(setUpAgentStatus:))]
        fn set_up_agent_status(&self, _sender: Option<&AnyObject>) {
            with_controller(|c| c.show_agent_setup());
        }

        #[unsafe(method(openConfig:))]
        fn open_config_action(&self, _sender: Option<&AnyObject>) {
            open_config();
        }

        /// ⌘, and the gear: open (or focus) the Settings window (SPEC §3.14.1).
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            crate::settings_window::open();
        }

        /// The gear menu's Activity entry (panel itself arrives with §3.15).
        #[unsafe(method(openActivity:))]
        fn open_activity(&self, _sender: Option<&AnyObject>) {
            crate::controller::open_activity_panel();
        }

        /// The system switched between light and dark (SPEC §3.6.2).
        #[unsafe(method(appearanceChanged:))]
        fn appearance_changed(&self, _notification: &NSNotification) {
            with_controller(|c| c.on_appearance_changed());
        }

        #[unsafe(method(keyboardChanged:))]
        fn keyboard_changed(&self, _notification: &NSNotification) {
            with_controller(|c| c.keyboard_changed());
        }
    }

    unsafe impl NSObjectProtocol for AppDelegate {}

    // SAFETY: method signatures match the protocol.
    unsafe impl NSMenuItemValidation for AppDelegate {
        /// Items that can do nothing are disabled (SPEC §6.5): one pure decision from the
        /// controller's snapshot; items without a command here always work.
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> objc2::runtime::Bool {
            let Some(command) = crate::menu::menu_command_for(item) else {
                return true.into();
            };
            let state = controller()
                .map_or(crate::menu::MenuState::default(), |c| c.menu_state());
            crate::menu::menu_enabled(state, command).into()
        }
    }

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            if self.ivars().booted.replace(true) {
                return;
            }
            boot::boot(self.mtm(), self);
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            self.terminate_reply()
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn terminate_after_last_window(&self, _app: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            Controller::shutdown();
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn did_become_active(&self, _notification: &NSNotification) {
            with_controller(|c| c.set_app_focus(true));
        }

        #[unsafe(method(applicationDidResignActive:))]
        fn did_resign_active(&self, _notification: &NSNotification) {
            with_controller(|c| c.set_app_focus(false));
        }
    }

    unsafe impl NSWindowDelegate for AppDelegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _window: &NSWindow) -> bool {
            self.should_close_window()
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _notification: &NSNotification) {
            with_controller(|c| c.window_key_changed(true));
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _notification: &NSNotification) {
            with_controller(|c| c.window_key_changed(false));
        }

        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn window_did_change_occlusion(&self, _notification: &NSNotification) {
            with_controller(|c| c.occlusion_changed());
        }

        #[unsafe(method(windowDidChangeScreen:))]
        fn window_did_change_screen(&self, _notification: &NSNotification) {
            with_controller(|c| c.screen_changed());
        }

        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            with_controller(|c| {
                c.window.layout_traffic_lights();
                c.window.relayout_header_title();
                c.schedule_save();
            });
        }

        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, _notification: &NSNotification) {
            with_controller(|c| c.schedule_save());
        }
    }

    unsafe impl NSSplitViewDelegate for AppDelegate {
        #[unsafe(method(splitView:constrainMinCoordinate:ofSubviewAt:))]
        fn constrain_min(&self, split: &NSSplitView, proposed: f64, index: isize) -> f64 {
            if index == 0 {
                return proposed.max(theme::SIDEBAR_MIN_WIDTH);
            }
            // The divider before the sub-agent panel: the terminal column keeps its minimum.
            let sidebar = split
                .subviews()
                .firstObject()
                .map_or(0.0, |view| view.frame().size.width);
            proposed.max(sidebar + crate::window::viewer::MIN_TERMINAL_WIDTH)
        }

        #[unsafe(method(splitView:constrainMaxCoordinate:ofSubviewAt:))]
        fn constrain_max(&self, split: &NSSplitView, proposed: f64, index: isize) -> f64 {
            if index == 0 {
                return proposed.min(theme::SIDEBAR_MAX_WIDTH);
            }
            proposed.min(split.bounds().size.width - crate::window::viewer::MIN_WIDTH)
        }

        /// Invisible but draggable divider with a 6 pt hit area (SPEC §3.7.1b).
        #[unsafe(method(splitView:effectiveRect:forDrawnRect:ofDividerAtIndex:))]
        fn effective_rect(
            &self,
            _split: &NSSplitView,
            _proposed: NSRect,
            drawn: NSRect,
            _index: isize,
        ) -> NSRect {
            let extra = (theme::DIVIDER_HIT - drawn.size.width) / 2.0;
            let origin = NSPoint::new(drawn.origin.x - extra, drawn.origin.y);
            NSRect::new(origin, NSSize::new(theme::DIVIDER_HIT, drawn.size.height))
        }

        /// Dragging the divider changes the width that is persisted; the header title's
        /// inset and its hue dot follow the terminal column's new width.
        #[unsafe(method(splitViewDidResizeSubviews:))]
        fn split_did_resize(&self, _notification: &NSNotification) {
            with_controller(|c| {
                c.window.relayout_header_title();
                c.schedule_save();
            });
        }

        /// The sidebar and the sub-agent panel keep their widths when the window is resized:
        /// the terminal column takes the change.
        #[unsafe(method(splitView:shouldAdjustSizeOfSubview:))]
        fn should_adjust(&self, split: &NSSplitView, view: &NSView) -> bool {
            let subviews = split.subviews();
            let keeps_width = |index: usize| {
                subviews
                    .iter()
                    .nth(index)
                    .is_some_and(|kept| std::ptr::eq(&*kept as *const NSView, view as *const NSView))
            };
            !(keeps_width(0) || keeps_width(2))
        }
    }
);

impl AppDelegate {
    pub fn new(mtm: MainThreadMarker) -> Retained<AppDelegate> {
        let this = mtm
            .alloc::<AppDelegate>()
            .set_ivars(DelegateIvars::default());
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }

    fn choose_directory(&self) -> Option<PathBuf> {
        let panel = NSOpenPanel::openPanel(self.mtm());
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(false);
        panel.setPrompt(Some(&NSString::from_str("Open Tab")));
        if panel.runModal() != NSModalResponseOK {
            return None;
        }
        let path = panel.URL()?.path()?;
        Some(PathBuf::from(path.to_string()))
    }

    fn terminate_reply(&self) -> NSApplicationTerminateReply {
        let Some(controller) = controller() else {
            return NSApplicationTerminateReply::TerminateNow;
        };
        let skip = controller.skip_quit_confirm.get();
        if skip || !controller.needs_confirm_quit() {
            return NSApplicationTerminateReply::TerminateNow;
        }
        let message = "A process is still running in at least one tab. Quitting will terminate it.";
        if crate::controller::confirm_alert(self.mtm(), "Quit Flaude?", message, "Quit") {
            NSApplicationTerminateReply::TerminateNow
        } else {
            NSApplicationTerminateReply::TerminateCancel
        }
    }

    fn should_close_window(&self) -> bool {
        let Some(controller) = controller() else {
            return true;
        };
        if controller.needs_confirm_quit() {
            let message =
                "A process is still running in at least one tab. Closing will terminate it.";
            if !crate::controller::confirm_alert(self.mtm(), "Close window?", message, "Close") {
                return false;
            }
        }
        controller.skip_quit_confirm.set(true);
        true
    }
}
