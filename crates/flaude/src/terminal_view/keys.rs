//! Keyboard handling for `TerminalView`, ported from Ghostty.app's `SurfaceView_AppKit.swift`
//! (`keyDown`, `flagsChanged`, `performKeyEquivalent`). SPEC §6.1.

use super::TerminalView;
use super::input::*;
use super::layout::LayoutId;
use crate::ghostty::SurfaceHandle;
use ghostty_sys as sys;
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::NSString;

/// Outcome of running one key event through the input method.
struct Composition {
    /// The key switched the keyboard layout: an input method took it, nothing is sent.
    layout_changed: bool,
    marked_before: bool,
    composing: bool,
    texts: Vec<String>,
}

const REAL_MODIFIERS: [NSEventModifierFlags; 4] = [
    NSEventModifierFlags::Shift,
    NSEventModifierFlags::Control,
    NSEventModifierFlags::Option,
    NSEventModifierFlags::Command,
];

fn string_or_empty(s: Option<Retained<NSString>>) -> String {
    s.map(|s| s.to_string()).unwrap_or_default()
}

/// `true` for a single C0 control character, which belongs to the IME while composing.
fn is_composing_control(text: Option<&str>, composing: bool) -> bool {
    let Some(text) = text else { return false };
    let mut chars = text.chars();
    match (composing, chars.next(), chars.next()) {
        (true, Some(c), None) => (c as u32) < 0x20,
        _ => false,
    }
}

/// Whether the modifier behind `keycode` is down on the physical side that was pressed.
fn modifier_side_pressed(keycode: u16, flags: NSEventModifierFlags) -> bool {
    match keycode {
        0x3C => flags.0 & NX_DEVICERSHIFTKEYMASK != 0,
        0x3E => flags.0 & NX_DEVICERCTLKEYMASK != 0,
        0x3D => flags.0 & NX_DEVICERALTKEYMASK != 0,
        0x36 => flags.0 & NX_DEVICERCMDKEYMASK != 0,
        _ => true,
    }
}

fn modifier_for_keycode(keycode: u16) -> Option<u32> {
    match keycode {
        0x39 => Some(sys::GHOSTTY_MODS_CAPS),
        0x38 | 0x3C => Some(sys::GHOSTTY_MODS_SHIFT),
        0x3B | 0x3E => Some(sys::GHOSTTY_MODS_CTRL),
        0x3A | 0x3D => Some(sys::GHOSTTY_MODS_ALT),
        0x37 | 0x36 => Some(sys::GHOSTTY_MODS_SUPER),
        _ => None,
    }
}

impl TerminalView {
    pub(super) fn interpret(&self, event: &NSEvent) {
        let events = objc2_foundation::NSArray::from_slice(&[event]);
        self.interpretKeyEvents(&events);
    }

    pub(super) fn key_action(
        &self,
        action: sys::ghostty_input_action_e,
        event: &NSEvent,
        translation_event: Option<&NSEvent>,
        text: Option<&str>,
        composing: bool,
    ) -> bool {
        let Some(surface) = self.surface() else {
            return false;
        };
        let mut ev = key_event(action, event, translation_event.map(|e| e.modifierFlags()));
        ev.composing = composing;
        let text = text
            .and_then(key_event_text)
            .and_then(|t| std::ffi::CString::new(t).ok());
        if let Some(c) = &text {
            ev.text = c.as_ptr();
        }
        surface.key(ev)
    }

    pub(super) fn committed_text_action(
        &self,
        action: sys::ghostty_input_action_e,
        text: &str,
    ) -> bool {
        let Some(surface) = self.surface() else {
            return false;
        };
        let Ok(c) = std::ffi::CString::new(text) else {
            return false;
        };
        let ev = sys::ghostty_input_key_s {
            action,
            mods: sys::GHOSTTY_MODS_NONE,
            consumed_mods: sys::GHOSTTY_MODS_NONE,
            keycode: 0,
            text: c.as_ptr(),
            unshifted_codepoint: 0,
            composing: false,
        };
        surface.key(ev)
    }

    /// After an IME commit, only navigation keys are replayed to the terminal.
    fn replays_after_commit(event: &NSEvent) -> bool {
        // macOS virtual key codes: left 0x7B, right 0x7C, down 0x7D, up 0x7E.
        let modifiers = REAL_MODIFIERS.iter().fold(0, |acc, m| acc | m.0);
        let any_modifier = event.modifierFlags().0 & modifiers != 0;
        match event.keyCode() {
            0x7C..=0x7E => true,
            0x7B => any_modifier,
            _ => false,
        }
    }

    // --- keyDown ------------------------------------------------------------------

    pub(super) fn key_down_impl(&self, event: &NSEvent) {
        let Some(surface) = self.surface() else {
            self.interpret(event);
            return;
        };
        if self.ivars().exited.get() {
            self.exited_key(event);
            return;
        }
        let translation_event = Self::translation_event(surface, event);
        let action = if event.isARepeat() {
            sys::GHOSTTY_ACTION_REPEAT
        } else {
            sys::GHOSTTY_ACTION_PRESS
        };
        let composition = self.interpret_collecting_text(&translation_event);
        self.send_composition(action, event, &translation_event, composition);
    }

    /// The shell is gone and the banner is showing: Enter restarts; swallow the rest.
    fn exited_key(&self, event: &NSEvent) {
        if let Some(id) = self.tab_id() {
            crate::controller::on_exited_key(id, event.keyCode());
        }
    }

    /// The event used for text translation (honours option-as-alt).
    fn translation_event(surface: SurfaceHandle, event: &NSEvent) -> Retained<NSEvent> {
        let original = event.modifierFlags();
        let wanted = event_flags(surface.translation_mods(ghostty_mods(original)));
        // Hidden bits in the event matter for some dead keys: only toggle the four real ones.
        let mut bits = original.0;
        for flag in REAL_MODIFIERS {
            if wanted.contains(flag) {
                bits |= flag.0;
            } else {
                bits &= !flag.0;
            }
        }
        let modifiers = NSEventModifierFlags(bits);
        // Reuse the original event when nothing changed: required for e.g. Korean input.
        if modifiers == original {
            return event.retain();
        }
        Self::rebuild_event(event, modifiers).unwrap_or_else(|| event.retain())
    }

    fn rebuild_event(
        event: &NSEvent,
        modifiers: NSEventModifierFlags,
    ) -> Option<Retained<NSEvent>> {
        let characters = event
            .charactersByApplyingModifiers(modifiers)
            .unwrap_or_else(|| NSString::from_str(""));
        let ignoring = event
            .charactersIgnoringModifiers()
            .unwrap_or_else(|| NSString::from_str(""));
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            event.r#type(),
            event.locationInWindow(),
            modifiers,
            event.timestamp(),
            event.windowNumber(),
            None,
            &characters,
            &ignoring,
            event.isARepeat(),
            event.keyCode(),
        )
    }

    /// Run the event through `interpretKeyEvents:`, collecting text the IME commits.
    fn interpret_collecting_text(&self, translation_event: &NSEvent) -> Composition {
        // A non-None accumulator marks "inside keyDown".
        *self.ivars().key_text_accumulator.borrow_mut() = Some(Vec::new());
        let marked_before = self.has_marked_text_impl();
        // Layout switches are only detected outside a composition (SPEC §6.2).
        let layout_before = if marked_before {
            None
        } else {
            LayoutId::current()
        };
        // We are in a keyDown, so a command-modded event need not be redispatched.
        self.ivars().last_perform_key.set(None);
        self.interpret(translation_event);
        self.sync_preedit(marked_before);
        let composing = self.has_marked_text_impl() || marked_before;
        let texts = self
            .ivars()
            .key_text_accumulator
            .borrow_mut()
            .take()
            .unwrap_or_default();
        let layout_changed = Self::layout_changed_since(layout_before);
        Composition {
            layout_changed,
            marked_before,
            composing,
            texts,
        }
    }

    fn layout_changed_since(before: Option<LayoutId>) -> bool {
        let Some(before) = before else { return false };
        match LayoutId::current() {
            Some(now) => !now.is_same_as(&before),
            None => false,
        }
    }

    fn send_composition(
        &self,
        action: sys::ghostty_input_action_e,
        event: &NSEvent,
        translation_event: &NSEvent,
        composition: Composition,
    ) {
        if composition.layout_changed {
            return;
        }
        if composition.marked_before && !composition.texts.is_empty() {
            self.send_committed_preedit(action, event, translation_event, &composition);
        } else if !composition.texts.is_empty() {
            self.send_texts(action, event, translation_event, &composition);
        } else {
            self.send_plain_key(action, event, translation_event, composition.composing);
        }
    }

    /// The IME committed (part of) the preedit while handling a key that must not itself be
    /// encoded: send the committed text, then maybe replay a navigation key.
    fn send_committed_preedit(
        &self,
        action: sys::ghostty_input_action_e,
        event: &NSEvent,
        translation_event: &NSEvent,
        composition: &Composition,
    ) {
        for text in &composition.texts {
            if !is_composing_control(Some(text), composition.composing) {
                self.committed_text_action(action, text);
            }
        }
        if Self::replays_after_commit(translation_event) {
            self.key_action(action, event, Some(translation_event), None, false);
        }
    }

    fn send_texts(
        &self,
        action: sys::ghostty_input_action_e,
        event: &NSEvent,
        translation_event: &NSEvent,
        composition: &Composition,
    ) {
        for text in &composition.texts {
            if !is_composing_control(Some(text), composition.composing) {
                self.key_action(action, event, Some(translation_event), Some(text), false);
            }
        }
    }

    fn send_plain_key(
        &self,
        action: sys::ghostty_input_action_e,
        event: &NSEvent,
        translation_event: &NSEvent,
        composing: bool,
    ) {
        let characters = event.characters().map(|s| s.to_string());
        if is_composing_control(characters.as_deref(), composing) {
            return;
        }
        let text = ghostty_characters(translation_event);
        self.key_action(
            action,
            event,
            Some(translation_event),
            text.as_deref(),
            composing,
        );
    }

    // --- flagsChanged ---------------------------------------------------------------

    pub(super) fn flags_changed_impl(&self, event: &NSEvent) {
        let Some(modifier) = modifier_for_keycode(event.keyCode()) else {
            return;
        };
        // Don't touch mods in the middle of a preedit.
        if self.has_marked_text_impl() {
            return;
        }
        let flags = event.modifierFlags();
        let down = ghostty_mods(flags) & modifier != 0;
        let pressed = down && modifier_side_pressed(event.keyCode(), flags);
        let action = if pressed {
            sys::GHOSTTY_ACTION_PRESS
        } else {
            sys::GHOSTTY_ACTION_RELEASE
        };
        self.key_action(action, event, None, None, false);
    }

    // --- performKeyEquivalent -----------------------------------------------------

    pub(super) fn perform_key_equivalent_impl(&self, event: &NSEvent) -> bool {
        // Only when focused: some key events (e.g. C-/) are sent to the first view in the
        // hierarchy rather than the first responder.
        if event.r#type() != NSEventType::KeyDown || !self.ivars().focused.get() {
            return false;
        }
        let Some(surface) = self.surface() else {
            return false;
        };
        // 1. Flaude app shortcuts take precedence (SPEC §6.1.1a), 2. then Ghostty bindings.
        if self.try_menu_shortcut(event) || self.try_ghostty_binding(surface, event) {
            return true;
        }
        // 3. Special control keys.
        match self.control_equivalent(event) {
            Some(equivalent) => self.dispatch_equivalent(event, &equivalent),
            None => false,
        }
    }

    fn try_menu_shortcut(&self, event: &NSEvent) -> bool {
        let flags = event.modifierFlags();
        let candidate = flags.contains(NSEventModifierFlags::Command)
            || flags.contains(NSEventModifierFlags::Control);
        if !candidate {
            return false;
        }
        let app = NSApplication::sharedApplication(self.mtm());
        app.mainMenu()
            .is_some_and(|menu| menu.performKeyEquivalent(event))
    }

    fn try_ghostty_binding(&self, surface: SurfaceHandle, event: &NSEvent) -> bool {
        let mut ghostty_event = key_event(sys::GHOSTTY_ACTION_PRESS, event, None);
        let characters =
            std::ffi::CString::new(string_or_empty(event.characters())).unwrap_or_default();
        ghostty_event.text = characters.as_ptr();
        if surface.key_is_binding(ghostty_event).is_none() {
            return false;
        }
        self.key_down_impl(event);
        true
    }

    /// Replacement characters for keys AppKit would otherwise mishandle, or `None` to pass.
    fn control_equivalent(&self, event: &NSEvent) -> Option<String> {
        let flags = event.modifierFlags();
        match string_or_empty(event.charactersIgnoringModifiers()).as_str() {
            // Pass C-<return> through verbatim (prevents the default context-menu equivalent).
            "\r" => flags
                .contains(NSEventModifierFlags::Control)
                .then(|| "\r".to_string()),
            // Treat C-/ as C-_ so macOS doesn't beep.
            "/" => Self::is_only_control(flags).then(|| "_".to_string()),
            _ => self.stashed_equivalent(event, flags),
        }
    }

    fn is_only_control(flags: NSEventModifierFlags) -> bool {
        let others = NSEventModifierFlags::Shift.0
            | NSEventModifierFlags::Command.0
            | NSEventModifierFlags::Option.0;
        flags.contains(NSEventModifierFlags::Control) && flags.0 & others == 0
    }

    /// Command/control events AppKit routes back through `doCommandBySelector:`: remember the
    /// first pass by timestamp and encode the event when it returns.
    fn stashed_equivalent(&self, event: &NSEvent, flags: NSEventModifierFlags) -> Option<String> {
        // Synthetic events (e.g. produced by Cmd+period -> cancel:) have a zero timestamp.
        if event.timestamp() == 0.0 {
            return None;
        }
        let has_cmd_or_ctrl = flags.contains(NSEventModifierFlags::Command)
            || flags.contains(NSEventModifierFlags::Control);
        if !has_cmd_or_ctrl {
            self.ivars().last_perform_key.set(None);
            return None;
        }
        let timestamp = event.timestamp();
        if self.ivars().last_perform_key.take() == Some(timestamp) {
            return Some(string_or_empty(event.characters()));
        }
        self.ivars().last_perform_key.set(Some(timestamp));
        None
    }

    fn dispatch_equivalent(&self, event: &NSEvent, equivalent: &str) -> bool {
        let text = NSString::from_str(equivalent);
        let synthetic = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            event.locationInWindow(),
            event.modifierFlags(),
            event.timestamp(),
            event.windowNumber(),
            None,
            &text,
            &text,
            event.isARepeat(),
            event.keyCode(),
        );
        if let Some(e) = synthetic {
            self.key_down_impl(&e);
        }
        true
    }
}
