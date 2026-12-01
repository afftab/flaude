//! Input helpers: modifier mapping and key-event construction (ported from Ghostty.app's
//! `Ghostty.ghosttyMods`, `NSEvent.ghosttyKeyEvent` and `NSEvent.ghosttyCharacters`).

use ghostty_sys as sys;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventPhase, NSEventType};

// Device-dependent modifier bits (IOKit `NX_DEVICE*KEYMASK`).
pub const NX_DEVICERSHIFTKEYMASK: usize = 0x0000_0004;
pub const NX_DEVICERCMDKEYMASK: usize = 0x0000_0010;
pub const NX_DEVICERALTKEYMASK: usize = 0x0000_0040;
pub const NX_DEVICERCTLKEYMASK: usize = 0x0000_2000;

pub fn ghostty_mods(flags: NSEventModifierFlags) -> sys::ghostty_input_mods_e {
    let mut mods: u32 = sys::GHOSTTY_MODS_NONE;
    if flags.contains(NSEventModifierFlags::Shift) {
        mods |= sys::GHOSTTY_MODS_SHIFT;
    }
    if flags.contains(NSEventModifierFlags::Control) {
        mods |= sys::GHOSTTY_MODS_CTRL;
    }
    if flags.contains(NSEventModifierFlags::Option) {
        mods |= sys::GHOSTTY_MODS_ALT;
    }
    if flags.contains(NSEventModifierFlags::Command) {
        mods |= sys::GHOSTTY_MODS_SUPER;
    }
    if flags.contains(NSEventModifierFlags::CapsLock) {
        mods |= sys::GHOSTTY_MODS_CAPS;
    }
    let raw = flags.0;
    if raw & NX_DEVICERSHIFTKEYMASK != 0 {
        mods |= sys::GHOSTTY_MODS_SHIFT_RIGHT;
    }
    if raw & NX_DEVICERCTLKEYMASK != 0 {
        mods |= sys::GHOSTTY_MODS_CTRL_RIGHT;
    }
    if raw & NX_DEVICERALTKEYMASK != 0 {
        mods |= sys::GHOSTTY_MODS_ALT_RIGHT;
    }
    if raw & NX_DEVICERCMDKEYMASK != 0 {
        mods |= sys::GHOSTTY_MODS_SUPER_RIGHT;
    }
    mods
}

/// Only the four "real" modifiers, as AppKit flags.
pub fn event_flags(mods: sys::ghostty_input_mods_e) -> NSEventModifierFlags {
    let mut f = NSEventModifierFlags(0);
    if mods & sys::GHOSTTY_MODS_SHIFT != 0 {
        f |= NSEventModifierFlags::Shift;
    }
    if mods & sys::GHOSTTY_MODS_CTRL != 0 {
        f |= NSEventModifierFlags::Control;
    }
    if mods & sys::GHOSTTY_MODS_ALT != 0 {
        f |= NSEventModifierFlags::Option;
    }
    if mods & sys::GHOSTTY_MODS_SUPER != 0 {
        f |= NSEventModifierFlags::Command;
    }
    f
}

/// Build a Ghostty key event for `event`. `text` and `composing` are left for the caller.
pub fn key_event(
    action: sys::ghostty_input_action_e,
    event: &NSEvent,
    translation_mods: Option<NSEventModifierFlags>,
) -> sys::ghostty_input_key_s {
    let mut ev = sys::ghostty_input_key_s {
        action,
        mods: sys::GHOSTTY_MODS_NONE,
        consumed_mods: sys::GHOSTTY_MODS_NONE,
        keycode: event.keyCode() as u32,
        text: std::ptr::null(),
        unshifted_codepoint: 0,
        composing: false,
    };
    let flags = event.modifierFlags();
    ev.mods = ghostty_mods(flags);
    // Control and command never contribute to text translation; assume the rest did.
    let consumed = translation_mods.unwrap_or(flags);
    let consumed = NSEventModifierFlags(
        consumed.0 & !(NSEventModifierFlags::Control.0 | NSEventModifierFlags::Command.0),
    );
    ev.consumed_mods = ghostty_mods(consumed);

    let ty = event.r#type();
    if (ty == NSEventType::KeyDown || ty == NSEventType::KeyUp)
        && let Some(chars) = event.charactersByApplyingModifiers(NSEventModifierFlags(0))
        && let Some(c) = chars.to_string().chars().next()
    {
        ev.unshifted_codepoint = c as u32;
    }
    ev
}

/// Text to attach to a key event; avoids control characters and private-use function keys.
pub fn ghostty_characters(event: &NSEvent) -> Option<String> {
    let characters = event.characters()?.to_string();
    let mut it = characters.chars();
    if let (Some(c), None) = (it.next(), it.next()) {
        let v = c as u32;
        if v < 0x20 {
            let mut f = event.modifierFlags();
            f = NSEventModifierFlags(f.0 & !NSEventModifierFlags::Control.0);
            return event
                .charactersByApplyingModifiers(f)
                .map(|s| s.to_string());
        }
        if (0xF700..=0xF8FF).contains(&v) {
            return None;
        }
    }
    Some(characters)
}

/// `String.keyEventText`: non-empty and not starting with an ASCII control character.
pub fn key_event_text(s: &str) -> Option<&str> {
    let first = s.chars().next()?;
    if (first as u32) < 0x20 || first as u32 == 0x7F {
        None
    } else {
        Some(s)
    }
}

/// Scroll mods: bit 0 = precision, bits 1..=3 = momentum phase.
pub fn scroll_mods(precision: bool, phase: NSEventPhase) -> sys::ghostty_input_scroll_mods_t {
    let momentum: i32 = if phase == NSEventPhase::Began {
        sys::GHOSTTY_MOUSE_MOMENTUM_BEGAN as i32
    } else if phase == NSEventPhase::Stationary {
        sys::GHOSTTY_MOUSE_MOMENTUM_STATIONARY as i32
    } else if phase == NSEventPhase::Changed {
        sys::GHOSTTY_MOUSE_MOMENTUM_CHANGED as i32
    } else if phase == NSEventPhase::Ended {
        sys::GHOSTTY_MOUSE_MOMENTUM_ENDED as i32
    } else if phase == NSEventPhase::Cancelled {
        sys::GHOSTTY_MOUSE_MOMENTUM_CANCELLED as i32
    } else if phase == NSEventPhase::MayBegin {
        sys::GHOSTTY_MOUSE_MOMENTUM_MAY_BEGIN as i32
    } else {
        sys::GHOSTTY_MOUSE_MOMENTUM_NONE as i32
    };
    (precision as i32) | (momentum << 1)
}

pub fn mouse_button_from_number(n: isize) -> sys::ghostty_input_mouse_button_e {
    match n {
        0 => sys::GHOSTTY_MOUSE_LEFT,
        1 => sys::GHOSTTY_MOUSE_RIGHT,
        2 => sys::GHOSTTY_MOUSE_MIDDLE,
        3 => sys::GHOSTTY_MOUSE_EIGHT,
        4 => sys::GHOSTTY_MOUSE_NINE,
        5 => sys::GHOSTTY_MOUSE_SIX,
        6 => sys::GHOSTTY_MOUSE_SEVEN,
        7 => sys::GHOSTTY_MOUSE_FOUR,
        8 => sys::GHOSTTY_MOUSE_FIVE,
        9 => sys::GHOSTTY_MOUSE_TEN,
        10 => sys::GHOSTTY_MOUSE_ELEVEN,
        _ => sys::GHOSTTY_MOUSE_UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mods_roundtrip() {
        let f = NSEventModifierFlags::Shift | NSEventModifierFlags::Command;
        let m = ghostty_mods(f);
        assert_eq!(m, sys::GHOSTTY_MODS_SHIFT | sys::GHOSTTY_MODS_SUPER);
        assert_eq!(event_flags(m), f);
    }

    #[test]
    fn right_side_bits() {
        let f = NSEventModifierFlags(NSEventModifierFlags::Option.0 | NX_DEVICERALTKEYMASK);
        let m = ghostty_mods(f);
        assert!(m & sys::GHOSTTY_MODS_ALT != 0 && m & sys::GHOSTTY_MODS_ALT_RIGHT != 0);
    }

    #[test]
    fn key_text_filters_controls() {
        assert_eq!(key_event_text("a"), Some("a"));
        assert_eq!(key_event_text("\r"), None);
        assert_eq!(key_event_text("\x7f"), None);
        assert_eq!(key_event_text(""), None);
    }

    #[test]
    fn mouse_buttons_follow_ghostty_numbering() {
        assert_eq!(mouse_button_from_number(0), sys::GHOSTTY_MOUSE_LEFT);
        assert_eq!(mouse_button_from_number(1), sys::GHOSTTY_MOUSE_RIGHT);
        assert_eq!(mouse_button_from_number(2), sys::GHOSTTY_MOUSE_MIDDLE);
        assert_eq!(mouse_button_from_number(3), sys::GHOSTTY_MOUSE_EIGHT);
        assert_eq!(mouse_button_from_number(99), sys::GHOSTTY_MOUSE_UNKNOWN);
    }

    #[test]
    fn scroll_mod_bits() {
        assert_eq!(scroll_mods(true, NSEventPhase::None), 1);
        assert_eq!(scroll_mods(false, NSEventPhase::Began), 2);
        assert_eq!(scroll_mods(true, NSEventPhase::Ended), 1 | (4 << 1));
    }
}
