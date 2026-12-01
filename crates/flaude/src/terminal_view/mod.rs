//! `TerminalView`: the NSView libghostty renders into (SPEC §5–§6).
//!
//! Ported from Ghostty.app's `SurfaceView_AppKit.swift`: geometry, focus, keyboard
//! (including `interpretKeyEvents` + `NSTextInputClient`), basic mouse and scroll.

mod ime;
pub mod input;
mod keys;
mod layout;
mod pointer;

use crate::ghostty::SurfaceHandle;
use crate::tabs::TabId;
use ghostty_sys as sys;
use input::*;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};

pub struct TerminalViewIvars {
    surface: Cell<Option<SurfaceHandle>>,
    tab_id: Cell<Option<TabId>>,
    marked_text: RefCell<String>,
    /// `Some` while inside `keyDown:` (text committed by `insertText:` is collected here).
    key_text_accumulator: RefCell<Option<Vec<String>>>,
    focused: Cell<bool>,
    last_perform_key: Cell<Option<f64>>,
    content_size: Cell<NSSize>,
    prev_pressure_stage: Cell<isize>,
    lead_surrogate: Cell<Option<u16>>,
    /// The shell exited and the banner is up: keys go to the app, not the terminal.
    exited: Cell<bool>,
    cursor: RefCell<Option<Retained<NSCursor>>>,
}

define_class!(
    // SAFETY: NSView has no special subclassing requirements; no Drop impl.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeTerminalView"]
    #[ivars = TerminalViewIvars]
    pub struct TerminalView;

    impl TerminalView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let ok: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if ok {
                let key = self.window().is_some_and(|w| w.isKeyWindow());
                self.focus_did_change(key);
            }
            ok
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            let ok: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if ok {
                self.focus_did_change(false);
            }
            ok
        }

        // --- geometry (SPEC §5.2) -------------------------------------------------

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.size_did_change(size);
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            self.update_scale_and_size();
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            self.sync_display_id();
            self.update_scale_and_size();
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            crate::controller::on_view_appearance_changed();
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            for a in self.trackingAreas().iter() {
                self.removeTrackingArea(&a);
            }
            let opts = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::InVisibleRect
                | NSTrackingAreaOptions::ActiveAlways;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.frame(),
                    opts,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            if let Some(c) = self.ivars().cursor.borrow().as_ref() {
                self.addCursorRect_cursor(self.visibleRect(), c);
            }
        }

        // --- mouse (SPEC §6.3, basic) ----------------------------------------------

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(w) = self.window()
                && !self.ivars().focused.get() {
                    w.makeFirstResponder(Some(self));
                }
            let Some(s) = self.surface() else { return };
            s.mouse_button(true, sys::GHOSTTY_MOUSE_LEFT, ghostty_mods(event.modifierFlags()));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.ivars().prev_pressure_stage.set(0);
            let Some(s) = self.surface() else { return };
            s.mouse_button(false, sys::GHOSTTY_MOUSE_LEFT, ghostty_mods(event.modifierFlags()));
            s.mouse_pressure(0, 0.0);
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, event: &NSEvent) {
            let Some(s) = self.surface() else { return };
            let b = mouse_button_from_number(event.buttonNumber());
            s.mouse_button(true, b, ghostty_mods(event.modifierFlags()));
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            let Some(s) = self.surface() else { return };
            let b = mouse_button_from_number(event.buttonNumber());
            s.mouse_button(false, b, ghostty_mods(event.modifierFlags()));
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let Some(s) = self.surface() else {
                let _: () = unsafe { msg_send![super(self), rightMouseDown: event] };
                return;
            };
            if s.mouse_button(true, sys::GHOSTTY_MOUSE_RIGHT, ghostty_mods(event.modifierFlags())) {
                return;
            }
            let _: () = unsafe { msg_send![super(self), rightMouseDown: event] };
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            let Some(s) = self.surface() else {
                let _: () = unsafe { msg_send![super(self), rightMouseUp: event] };
                return;
            };
            if s.mouse_button(false, sys::GHOSTTY_MOUSE_RIGHT, ghostty_mods(event.modifierFlags())) {
                return;
            }
            let _: () = unsafe { msg_send![super(self), rightMouseUp: event] };
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            // Reset the position: it is -1/-1 after an exit and lots of mouse logic depends on it.
            self.send_mouse_pos(event);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, event: &NSEvent) {
            let Some(s) = self.surface() else { return };
            // While dragging we keep getting drag events outside the view; don't clobber them.
            if NSEvent::pressedMouseButtons() != 0 {
                return;
            }
            s.mouse_pos(-1.0, -1.0, ghostty_mods(event.modifierFlags()));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.send_mouse_pos(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.send_mouse_pos(event);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, event: &NSEvent) {
            self.send_mouse_pos(event);
        }

        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, event: &NSEvent) {
            self.send_mouse_pos(event);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let Some(s) = self.surface() else { return };
            let mut x = event.scrollingDeltaX();
            let mut y = event.scrollingDeltaY();
            let precision = event.hasPreciseScrollingDeltas();
            if precision {
                // Same subjective 2x multiplier as Ghostty.app.
                x *= 2.0;
                y *= 2.0;
            }
            s.mouse_scroll(x, y, scroll_mods(precision, event.momentumPhase()));
        }

        #[unsafe(method(pressureChangeWithEvent:))]
        fn pressure_change(&self, event: &NSEvent) {
            self.pressure_changed(event);
        }

        /// Right-click menu, only while the program has not captured the mouse.
        #[unsafe(method_id(menuForEvent:))]
        fn menu_for_event(&self, _event: &NSEvent) -> Option<Retained<NSMenu>> {
            self.context_menu()
        }

        // --- keyboard (SPEC §6.1) --------------------------------------------------

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.key_down_impl(event);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            if self.ivars().exited.get() {
                return;
            }
            self.key_action(sys::GHOSTTY_ACTION_RELEASE, event, None, None, false);
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            self.flags_changed_impl(event);
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            self.perform_key_equivalent_impl(event)
        }

        // --- edit actions (responder chain targets for the Edit menu) ---------------

        #[unsafe(method(copy:))]
        fn copy(&self, _sender: Option<&AnyObject>) {
            if let Some(s) = self.surface() {
                s.binding_action("copy_to_clipboard");
            }
        }

        #[unsafe(method(paste:))]
        fn paste(&self, _sender: Option<&AnyObject>) {
            if let Some(s) = self.surface() {
                s.binding_action("paste_from_clipboard");
            }
        }

        #[unsafe(method(selectAll:))]
        fn select_all(&self, _sender: Option<&AnyObject>) {
            if let Some(s) = self.surface() {
                s.binding_action("select_all");
            }
        }
    }
    unsafe impl NSObjectProtocol for TerminalView {}

    // SAFETY: method signatures match the protocol.
    unsafe impl NSMenuItemValidation for TerminalView {
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            self.validate_item(item)
        }
    }

    // SAFETY: method signatures match the protocol.
    unsafe impl NSDraggingDestination for TerminalView {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.perform_drop(info)
        }
    }

    // SAFETY: method signatures match the protocol.
    unsafe impl NSTextInputClient for TerminalView {
        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            self.has_marked_text_impl()
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            let len = self.ivars().marked_text.borrow().encode_utf16().count();
            if len == 0 { NSRange::new(0, 0) } else { NSRange::new(0, len) }
        }

        /// Called on every keystroke: only the offsets are wanted, so the selected text is
        /// never copied into a `String` here.
        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            let Some(s) = self.surface() else { return NSRange::new(0, 0) };
            match s.selection_range() {
                Some((start, len)) => NSRange::new(start as usize, len as usize),
                None => NSRange::new(0, 0),
            }
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(&self, string: &AnyObject, _selected: NSRange, _replacement: NSRange) {
            let text = ime::any_to_string(string);
            *self.ivars().marked_text.borrow_mut() = text;
            // Outside a keyDown (e.g. a keyboard layout switch mid-composition) sync immediately.
            if self.ivars().key_text_accumulator.borrow().is_none() {
                self.sync_preedit(true);
            }
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            self.unmark_text_impl();
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes_for_marked_text(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn attributed_substring(
            &self,
            range: NSRange,
            _actual: *mut NSRange,
        ) -> Option<Retained<NSAttributedString>> {
            if range.length == 0 {
                None
            } else {
                self.surface()
                    .and_then(|s| s.read_selection())
                    .map(|(text, _, _)| NSAttributedString::from_nsstring(&NSString::from_str(&text)))
            }
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index_for_point(&self, _point: NSPoint) -> usize {
            0
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect_for_character_range(&self, range: NSRange, _actual: *mut NSRange) -> NSRect {
            let frame = self.frame();
            let Some(s) = self.surface() else {
                return NSRect::new(frame.origin, NSSize::new(0.0, 0.0));
            };
            let (mut x, y, mut w, h) = s.ime_point();
            if range.length == 0 && w > 0.0 {
                // Positive width makes no sense for e.g. the dictation indicator.
                w = 0.0;
                x += 0.0;
            }
            // Ghostty uses a top-left origin; AppKit wants bottom-left.
            let view_rect = NSRect::new(NSPoint::new(x, frame.size.height - y), NSSize::new(w, h));
            let win_rect = self.convertRect_toView(view_rect, None);
            match self.window() {
                Some(win) => win.convertRectToScreen(win_rect),
                None => win_rect,
            }
        }

        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, string: &AnyObject, _replacement: NSRange) {
            self.insert_text_impl(string);
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command_by_selector(&self, _selector: Sel) {
            // Prevents the system beep for unhandled commands. Also re-dispatches
            // command-modified events that the key-equivalent path stashed (see
            // `perform_key_equivalent_impl`).
            let mtm = self.mtm();
            let app = NSApplication::sharedApplication(mtm);
            if let (Some(last), Some(current)) = (self.ivars().last_perform_key.get(), app.currentEvent())
                && last == current.timestamp() {
                    app.sendEvent(&current);
                }
        }
    }
);

/// The NSCursor for a Ghostty mouse shape, or `None` for the shapes AppKit cannot show
/// (the column/row resize variants need a direction argument Ghostty's shapes don't carry;
/// the same reason the deprecated cursor APIs above stay).
#[allow(deprecated)]
fn cursor_for_shape(shape: u32) -> Option<Retained<NSCursor>> {
    let cursor = match shape {
        sys::GHOSTTY_MOUSE_SHAPE_DEFAULT => NSCursor::arrowCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_TEXT => NSCursor::IBeamCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_VERTICAL_TEXT => NSCursor::IBeamCursorForVerticalLayout(),
        sys::GHOSTTY_MOUSE_SHAPE_POINTER => NSCursor::pointingHandCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_GRAB => NSCursor::openHandCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_GRABBING => NSCursor::closedHandCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_CONTEXT_MENU => NSCursor::contextualMenuCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_CROSSHAIR => NSCursor::crosshairCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_NOT_ALLOWED | sys::GHOSTTY_MOUSE_SHAPE_NO_DROP => {
            NSCursor::operationNotAllowedCursor()
        }
        sys::GHOSTTY_MOUSE_SHAPE_COL_RESIZE
        | sys::GHOSTTY_MOUSE_SHAPE_EW_RESIZE
        | sys::GHOSTTY_MOUSE_SHAPE_E_RESIZE
        | sys::GHOSTTY_MOUSE_SHAPE_W_RESIZE => NSCursor::resizeLeftRightCursor(),
        sys::GHOSTTY_MOUSE_SHAPE_ROW_RESIZE
        | sys::GHOSTTY_MOUSE_SHAPE_NS_RESIZE
        | sys::GHOSTTY_MOUSE_SHAPE_N_RESIZE
        | sys::GHOSTTY_MOUSE_SHAPE_S_RESIZE => NSCursor::resizeUpDownCursor(),
        _ => return None,
    };
    Some(cursor)
}
impl TerminalView {
    pub fn new(mtm: MainThreadMarker, tab_id: TabId, frame: NSRect) -> Retained<TerminalView> {
        let this = Self::alloc(mtm).set_ivars(TerminalViewIvars {
            surface: Cell::new(None),
            tab_id: Cell::new(Some(tab_id)),
            marked_text: RefCell::new(String::new()),
            key_text_accumulator: RefCell::new(None),
            focused: Cell::new(false),
            last_perform_key: Cell::new(None),
            content_size: Cell::new(frame.size),
            prev_pressure_stage: Cell::new(0),
            lead_surrogate: Cell::new(None),
            exited: Cell::new(false),
            cursor: RefCell::new(None),
        });
        // SAFETY: designated initialiser of NSView.
        let view: Retained<TerminalView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // NOTE: do not set `wantsLayer`: libghostty makes the view layer-hosting by assigning
        // its Metal layer *before* enabling `wantsLayer`.
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        view.accept_drops();
        view
    }

    /// Accept dropped files (typed as shell-escaped paths) and text (SPEC §6.4.3).
    fn accept_drops(&self) {
        // SAFETY: the statics are valid pasteboard type constants.
        let types =
            unsafe { NSArray::from_slice(&[NSPasteboardTypeFileURL, NSPasteboardTypeString]) };
        self.registerForDraggedTypes(&types);
    }

    pub fn tab_id(&self) -> Option<TabId> {
        self.ivars().tab_id.get()
    }

    pub fn surface(&self) -> Option<SurfaceHandle> {
        self.ivars().surface.get()
    }

    /// Attach/detach the (borrowed) surface handle. Detach before the surface is freed.
    pub fn set_surface(&self, s: Option<SurfaceHandle>) {
        self.ivars().surface.set(s);
        if s.is_some() {
            self.sync_display_id();
            self.update_scale_and_size();
        }
    }

    /// Whether this view is the window's current first responder.
    pub fn is_first_responder_in_window(&self) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        let Some(responder) = window.firstResponder() else {
            return false;
        };
        let this = self as *const TerminalView as *const u8;
        std::ptr::eq(&*responder as *const NSResponder as *const u8, this)
    }

    pub fn set_exited(&self, exited: bool) {
        self.ivars().exited.set(exited);
    }

    // The column/row resize cursors replacing these need a direction argument that Ghostty's shapes don't carry.
    #[allow(deprecated)]
    pub fn set_cursor_shape(&self, shape: u32) {
        let Some(cursor) = cursor_for_shape(shape) else {
            return;
        };
        *self.ivars().cursor.borrow_mut() = Some(cursor);
        if let Some(w) = self.window() {
            w.invalidateCursorRectsForView(self);
        }
    }

    /// Push the current scale, size and display id to the surface.
    pub fn sync_geometry(&self) {
        self.sync_display_id();
        self.update_scale_and_size();
    }

    /// Explicit focus sync (window key/resign-key, tab switches).
    pub fn set_focused(&self, focused: bool) {
        self.focus_did_change(focused);
    }

    fn focus_did_change(&self, focused: bool) {
        if self.ivars().focused.get() == focused {
            return;
        }
        self.ivars().focused.set(focused);
        if let Some(s) = self.surface() {
            s.set_focus(focused);
        }
        if focused && let Some(id) = self.tab_id() {
            crate::controller::on_view_focused(id);
        }
    }

    fn size_did_change(&self, size: NSSize) {
        self.ivars().content_size.set(size);
        let Some(s) = self.surface() else { return };
        let px = self.convertSizeToBacking(size);
        s.set_size(px.width as u32, px.height as u32);
    }

    fn update_scale_and_size(&self) {
        if let Some(w) = self.window() {
            // Layer-hosting view: keep the layer's scale in step with the window (no implicit animation).
            if let Some(layer) = self.layer() {
                objc2_quartz_core::CATransaction::begin();
                objc2_quartz_core::CATransaction::setDisableActions(true);
                layer.setContentsScale(w.backingScaleFactor());
                objc2_quartz_core::CATransaction::commit();
            }
        }
        let Some(s) = self.surface() else { return };
        let frame = self.frame();
        let fb = self.convertRectToBacking(frame);
        if frame.size.width > 0.0 && frame.size.height > 0.0 {
            s.set_content_scale(
                fb.size.width / frame.size.width,
                fb.size.height / frame.size.height,
            );
        }
        let px = self.convertSizeToBacking(self.ivars().content_size.get());
        s.set_size(px.width as u32, px.height as u32);
    }

    fn sync_display_id(&self) {
        let Some(s) = self.surface() else { return };
        let Some(win) = self.window() else { return };
        let Some(screen) = win.screen() else { return };
        let desc = screen.deviceDescription();
        let key = NSString::from_str("NSScreenNumber");
        if let Some(num) = desc.objectForKey(&key)
            && let Some(n) = num.downcast_ref::<NSNumber>()
        {
            s.set_display_id(n.unsignedIntValue());
        }
    }

    fn send_mouse_pos(&self, event: &NSEvent) {
        let Some(s) = self.surface() else { return };
        let pos = self.convertPoint_fromView(event.locationInWindow(), None);
        let h = self.frame().size.height;
        s.mouse_pos(pos.x, h - pos.y, ghostty_mods(event.modifierFlags()));
    }
}
