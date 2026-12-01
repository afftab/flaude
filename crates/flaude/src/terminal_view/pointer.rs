//! Pointer-adjacent features of `TerminalView`: the right-click menu, force-click look-up and
//! file/text drops (SPEC §6.3, §6.4).

use super::TerminalView;
use crate::clipboard;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::*;
use objc2_foundation::*;

/// Force-click pressure stage that triggers a look-up.
const FORCE_CLICK_STAGE: isize = 2;

impl TerminalView {
    /// Right-click menu (Copy, Paste, Select All, Clear). Only shown when the program has not
    /// captured the mouse; otherwise the click belongs to the program (SPEC §6.3.3).
    pub(super) fn context_menu(&self) -> Option<Retained<NSMenu>> {
        let surface = self.surface()?;
        if surface.mouse_captured() {
            return None;
        }
        let mtm = self.mtm();
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(""));
        menu.addItem(&Self::menu_item(mtm, "Copy", sel!(copy:), None));
        menu.addItem(&Self::menu_item(mtm, "Paste", sel!(paste:), None));
        menu.addItem(&Self::menu_item(mtm, "Select All", sel!(selectAll:), None));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let app_target = NSApplication::sharedApplication(mtm).delegate();
        let target: Option<&AnyObject> = app_target.as_ref().map(|delegate| delegate.as_ref());
        menu.addItem(&Self::menu_item(
            mtm,
            "Clear Screen",
            sel!(clearScreen:),
            target,
        ));
        Some(menu)
    }

    fn menu_item(
        mtm: objc2::MainThreadMarker,
        title: &str,
        action: objc2::runtime::Sel,
        target: Option<&AnyObject>,
    ) -> Retained<NSMenuItem> {
        // SAFETY: the action is implemented by the first responder chain or the app delegate.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(""),
            )
        };
        // SAFETY: the target outlives the menu.
        unsafe { item.setTarget(target) };
        item
    }

    /// Menu validation: Copy needs a selection (SPEC §6.4.1).
    pub(super) fn validate_item(&self, item: &NSMenuItem) -> bool {
        let Some(surface) = self.surface() else {
            return false;
        };
        let action = item.action();
        if action == Some(sel!(copy:)) {
            return surface.has_selection();
        }
        true
    }

    /// Pressure changes go to libghostty; the first force click looks the word up.
    pub(super) fn pressure_changed(&self, event: &NSEvent) {
        let Some(surface) = self.surface() else {
            return;
        };
        let stage = event.stage();
        surface.mouse_pressure(stage as u32, f64::from(event.pressure()));
        let previous = self.ivars().prev_pressure_stage.replace(stage);
        let crossed_into_force = previous < FORCE_CLICK_STAGE && stage == FORCE_CLICK_STAGE;
        if crossed_into_force && Self::force_click_enabled() {
            self.show_quick_look();
        }
    }

    fn force_click_enabled() -> bool {
        let key = NSString::from_str("com.apple.trackpad.forceClick");
        NSUserDefaults::standardUserDefaults().boolForKey(&key)
    }

    fn show_quick_look(&self) {
        let Some(surface) = self.surface() else {
            return;
        };
        let Some((word, x, y)) = surface.quicklook_word() else {
            return;
        };
        let text = NSAttributedString::from_nsstring(&NSString::from_str(&word));
        // Ghostty reports a top-left origin; AppKit wants bottom-left.
        let point = NSPoint::new(x, self.frame().size.height - y);
        self.showDefinitionForAttributedString_atPoint(Some(&text), point);
    }

    /// Text to type for a drop: file paths shell-escaped and space-joined, or plain text.
    pub(super) fn dropped_text(info: &ProtocolObject<dyn NSDraggingInfo>) -> Option<String> {
        clipboard::pasteboard_text(&info.draggingPasteboard(), true)
    }

    pub(super) fn perform_drop(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
        let Some(surface) = self.surface() else {
            return false;
        };
        let Some(text) = Self::dropped_text(info) else {
            return false;
        };
        surface.text(&text);
        true
    }
}
