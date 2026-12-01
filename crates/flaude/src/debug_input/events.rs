//! The event layer of the input driver: real `NSEvent`s built from driver intents and
//! posted into the application's own event queue (SPEC §11.4.1).
//!
//! Everything AppKit-specific lives here so the parser stays pure. Events are posted into
//! the application's event queue with `postEvent:` (appended at the end, so the order the
//! script wrote them in is the order AppKit sees) because mouse tracking loops
//! (NSTableView's `mouseDown:`, context menu sessions) pull their follow-up events (the
//! matching up/drag events, menu keys) out of that queue with `nextEventMatchingMask:`;
//! handing events to `sendEvent:` directly would hang or skip them.

use super::script::{Chord, Key};
use objc2::{ClassType, Encode, Encoding, RefEncode, msg_send, rc::Retained};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSGraphicsContext};
use objc2_foundation::NSProcessInfo;
use std::cell::Cell;

/// The CGEvent field that `+[NSEvent eventWithCGEvent:]` maps into `windowNumber`
/// (verified empirically on macOS 27; there is no named constant for it in headers).
const CG_WINDOW_FIELD: u32 = 51;

/// Opaque CGEvent carrying the type code `eventWithCGEvent:` demands (`^{__CGEvent=}`);
/// the pointee is never dereferenced on the Rust side.
#[repr(C)]
struct CGEvent {
    _priv: [u8; 0],
}

unsafe impl Encode for CGEvent {
    const ENCODING: Encoding = Encoding::Struct("__CGEvent", &[]);
}

unsafe impl RefEncode for CGEvent {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
}

// The CGEvent FFI covers exactly the entry points `Poster::scroll` needs — the NSEvent
// scroll-wheel constructor no longer exists on macOS 27. Signatures from
// ApplicationServices/CGEvent.h; CGEventRef is a CFType pointer.
unsafe extern "C" {
    fn CGEventCreateScrollWheelEvent(
        allocator: *const std::os::raw::c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        ...
    ) -> *mut std::os::raw::c_void;
    fn CGEventCreateMouseEvent(
        allocator: *const std::os::raw::c_void,
        mouse_type: u32,
        point: CGPoint,
        mouse_button: u32,
    ) -> *mut std::os::raw::c_void;
    fn CGEventSetIntegerValueField(event: *mut std::os::raw::c_void, field: u32, value: i64);
    fn CGEventSetLocation(event: *mut std::os::raw::c_void, x: f64, y: f64);
    fn CGEventPost(tap: u32, event: *mut std::os::raw::c_void);
    fn CFRelease(cf: *mut std::os::raw::c_void);
}

/// A CG global top-left point (Core Graphics location type).
#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

const CG_HID_EVENT_TAP: u32 = 0;
const CG_LEFT_MOUSE_DOWN: u32 = 1;
const CG_LEFT_MOUSE_UP: u32 = 2;
const CG_MOUSE_BUTTON_LEFT: u32 = 0;
const CG_MOUSE_CLICK_STATE: u32 = 1;

/// CG wheel value for a `scroll <delta>` line. Positive script delta means scroll down,
/// which in AppKit's natural scrolling is a NEGATIVE wheel delta; the absolute scale is
/// damped by AppKit for phase-less precise events (~280 pt per 5000 script points), so
/// tests scroll against the limits with several swipes instead of exact distances.
fn wheel(delta: f64) -> i32 {
    let scaled = (-delta) * 10.0;
    scaled.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

/// Virtual key codes and `characters` for the named keys the driver can press
/// (US ANSI layout, HIToolbox `kVK_*` values).
const NAMED_KEYS: &[(&str, u16, char)] = &[
    ("return", 36, '\r'),
    ("enter", 36, '\r'),
    ("escape", 53, '\u{1b}'),
    ("tab", 48, '\t'),
    ("delete", 51, '\u{7f}'),
    ("forward-delete", 117, '\u{f728}'),
    ("space", 49, ' '),
    ("left", 123, '\u{f702}'),
    ("right", 124, '\u{f703}'),
    ("down", 125, '\u{f701}'),
    ("up", 126, '\u{f700}'),
    ("home", 115, '\u{f729}'),
    ("end", 119, '\u{f72b}'),
    ("pageup", 116, '\u{f72c}'),
    ("pagedown", 121, '\u{f72d}'),
    ("help", 114, '\u{f746}'),
    ("f1", 122, '\u{f704}'),
    ("f2", 120, '\u{f705}'),
    ("f3", 99, '\u{f706}'),
    ("f4", 118, '\u{f707}'),
    ("f5", 96, '\u{f708}'),
    ("f6", 97, '\u{f709}'),
    ("f7", 98, '\u{f70a}'),
    ("f8", 100, '\u{f70b}'),
    ("f9", 101, '\u{f70c}'),
    ("f10", 109, '\u{f70d}'),
    ("f11", 103, '\u{f70e}'),
    ("f12", 111, '\u{f70f}'),
];

/// Virtual key code and `characters` for a named key.
fn named_key(name: &str) -> Option<(u16, char)> {
    let found = NAMED_KEYS.iter().find(|(key, _, _)| *key == name)?;
    Some((found.1, found.2))
}

/// US ANSI layout codes for ASCII that can be typed without modifiers
/// (HIToolbox `kVK_ANSI_*` values).
/// US ANSI key codes for characters that can be typed without modifiers
/// (HIToolbox `kVK_ANSI_*` values, in the layout's order).
const PLAIN_KEYS: &[(char, u16)] = &[
    ('a', 0x00),
    ('s', 0x01),
    ('d', 0x02),
    ('f', 0x03),
    ('h', 0x04),
    ('g', 0x05),
    ('z', 0x06),
    ('x', 0x07),
    ('c', 0x08),
    ('v', 0x09),
    ('b', 0x0B),
    ('q', 0x0C),
    ('w', 0x0D),
    ('e', 0x0E),
    ('r', 0x0F),
    ('y', 0x10),
    ('t', 0x11),
    ('1', 0x12),
    ('2', 0x13),
    ('3', 0x14),
    ('4', 0x15),
    ('6', 0x16),
    ('5', 0x17),
    ('=', 0x18),
    ('9', 0x19),
    ('7', 0x1A),
    ('-', 0x1B),
    ('8', 0x1C),
    ('0', 0x1D),
    (']', 0x1E),
    ('o', 0x1F),
    ('u', 0x20),
    ('[', 0x21),
    ('i', 0x22),
    ('p', 0x23),
    ('l', 0x25),
    ('j', 0x26),
    ('\'', 0x27),
    ('k', 0x28),
    (';', 0x29),
    ('\\', 0x2A),
    (',', 0x2B),
    ('/', 0x2C),
    ('n', 0x2D),
    ('m', 0x2E),
    ('.', 0x2F),
    ('`', 0x32),
    (' ', 49),
    ('\t', 48),
    ('\r', 36),
    ('\u{7f}', 51),
    ('\u{1b}', 53),
];

/// Key code for one character typed without modifiers; `Shift` is not a code here.
fn plain_key(c: char) -> Option<u16> {
    if c.is_ascii_uppercase() {
        return plain_key(c.to_ascii_lowercase());
    }
    let found = PLAIN_KEYS.iter().find(|(key, _)| *key == c)?;
    Some(found.1)
}

/// The `characters` AppKit reports for a named key: with Shift held, Tab is the C0 control
/// "backtab" (`\u{19}`), not `\t` (real events look the same; without the distinction a
/// menu's ⌃⇧⇥ equivalent matches the plain ⌃⇥ item instead).
fn named_characters(name: &str, c: char, shift: bool) -> String {
    if shift && name == "tab" {
        return "\u{19}".to_string();
    }
    c.to_string()
}

/// Whether `key` is one real events flag as a function key (`NSEventModifierFlags::Function`
/// is part of their modifier flags; AppKit's menu-key-equivalent matching only tells ⌃⇥ and
/// ⌃⇧⇥ apart when the bit is present).
fn is_function_key(key: &Key) -> bool {
    let Key::Named(name) = key else {
        return false;
    };
    matches!(
        name.as_str(),
        "tab"
            | "forward-delete"
            | "left"
            | "right"
            | "down"
            | "up"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "help"
            | "f1"
            | "f2"
            | "f3"
            | "f4"
            | "f5"
            | "f6"
            | "f7"
            | "f8"
            | "f9"
            | "f10"
            | "f11"
            | "f12"
    )
}

/// Key code, `characters` and `charactersIgnoringModifiers` for one chord press.
pub fn key_parts(chord: &Chord) -> (u16, String, String) {
    match &chord.key {
        Key::Named(name) => {
            let (code, c) = named_key(name).expect("caller checked chord_is_pressable");
            let ignoring = c.to_string();
            let characters = named_characters(name, c, chord.shift);
            (code, characters, ignoring)
        }
        Key::Char(c) => {
            let code = plain_key(*c).unwrap_or(0);
            let unshifted = c.to_ascii_lowercase();
            let characters = if chord.shift {
                c.to_ascii_uppercase().to_string()
            } else {
                unshifted.to_string()
            };
            (code, characters, unshifted.to_string())
        }
    }
}

/// Whether `chord` presses a key the event layer knows a code for.
pub fn chord_is_pressable(chord: &Chord) -> bool {
    match &chord.key {
        Key::Named(name) => named_key(name).is_some(),
        Key::Char(c) => plain_key(*c).is_some(),
    }
}

fn chord_flags(chord: &Chord) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags(0);
    if chord.command {
        flags |= NSEventModifierFlags::Command;
    }
    if chord.shift {
        flags |= NSEventModifierFlags::Shift;
    }
    if chord.option {
        flags |= NSEventModifierFlags::Option;
    }
    if chord.control {
        flags |= NSEventModifierFlags::Control;
    }
    flags
}

/// One key event under construction: the pieces a keyDown/keyUp pair shares, bundled so
/// the posting method stays within the argument-count gate (SPEC §11.2).
struct KeyPress {
    kind: NSEventType,
    point: objc2_foundation::NSPoint,
    flags: NSEventModifierFlags,
    code: u16,
    characters: Retained<objc2_foundation::NSString>,
    ignoring: Retained<objc2_foundation::NSString>,
}

/// A posting context: the target window and the monotonically advancing timestamps and
/// event numbers real-looking events need.
pub struct Poster {
    app: Retained<NSApplication>,
    window: Cell<isize>,
    clock: Cell<f64>,
    event_number: Cell<isize>,
}

impl Poster {
    pub fn new(mtm: objc2::MainThreadMarker, window: isize) -> Poster {
        Poster {
            app: NSApplication::sharedApplication(mtm),
            window: Cell::new(window),
            clock: Cell::new(NSProcessInfo::processInfo().systemUptime()),
            event_number: Cell::new(1),
        }
    }

    /// Retarget later events at another window (e.g. the Settings window).
    pub fn set_window(&self, window: isize) {
        self.window.set(window);
    }

    /// Advance the clock and return the next event timestamp (seconds since boot).
    fn tick(&self) -> f64 {
        let now = self.clock.get() + 0.05;
        self.clock.set(now);
        now
    }

    fn number(&self) -> isize {
        let n = self.event_number.get() + 1;
        self.event_number.set(n);
        n
    }

    /// Append `event` to the application's event queue. The tail, not the head: a command
    /// that posts several events (down then up, one key per character) must keep the script's
    /// order, and posting at the head would reverse them. Tracking loops still dequeue their
    /// follow-up events from the queue either way.
    fn post(&self, event: Option<Retained<NSEvent>>) {
        if let Some(event) = event {
            self.app.postEvent_atStart(&event, false);
        }
    }

    fn mouse(
        &self,
        kind: NSEventType,
        point: objc2_foundation::NSPoint,
        count: isize,
        pressure: f32,
    ) {
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            point,
            NSEventModifierFlags(0),
            self.tick(),
            self.window.get(),
            None::<&NSGraphicsContext>,
            self.number(),
            count,
            pressure,
        );
        self.post(event);
    }

    /// A click: for `count` > 1 the down/up pairs carry click counts 1..=count, exactly as a
    /// real multi-click looks to AppKit's tracking loops.
    pub fn click(&self, point: objc2_foundation::NSPoint, count: usize) {
        for n in 1..=count {
            self.mouse(NSEventType::LeftMouseDown, point, n as isize, 1.0);
            self.mouse(NSEventType::LeftMouseUp, point, n as isize, 0.0);
        }
    }

    pub fn right_click(&self, point: objc2_foundation::NSPoint) {
        self.mouse(NSEventType::RightMouseDown, point, 1, 1.0);
        self.mouse(NSEventType::RightMouseUp, point, 1, 0.0);
    }

    pub fn move_mouse(&self, point: objc2_foundation::NSPoint) {
        self.mouse(NSEventType::MouseMoved, point, 0, 0.0);
    }

    /// A precise scroll-wheel event (`delta` points, positive down) stamped with the
    /// current window number and located at `point` in that window's coordinates. macOS
    /// 27 removed `+[NSEvent scrollWheelEventWithType:...]` (the selector no longer
    /// resolves), so the event is built from a CGEvent; CG field 51 is what
    /// `+[NSEvent eventWithCGEvent:]` reads into `windowNumber`. The CG location maps
    /// into the stamped window's coordinates with an affine map, solved from two probe
    /// events so no screen or window geometry is assumed. The caller delivers the event
    /// to a concrete view's `scrollWheel:` (see `debug_input::execute`); posting cannot
    /// target a background window (scroll events route to the key window).
    pub fn scroll_event(
        &self,
        point: objc2_foundation::NSPoint,
        delta: f64,
    ) -> Option<Retained<NSEvent>> {
        // SAFETY: plain CGEvent construction; a null allocator means the current pool and
        // the returned event is a +1 CFType reference released below.
        let cg = unsafe { CGEventCreateScrollWheelEvent(std::ptr::null(), 0, 1, wheel(delta)) };
        if cg.is_null() {
            tracing::warn!("could not create the scroll CGEvent");
            return None;
        }
        // SAFETY: `cg` is a valid event (null-checked above); this field is the one
        // `eventWithCGEvent:` maps into `windowNumber` (verified empirically; real events
        // carry the same field).
        unsafe {
            CGEventSetIntegerValueField(cg, CG_WINDOW_FIELD, self.window.get() as i64);
        }
        let low = Self::cg_event_at(cg, 0.0, 0.0).locationInWindow();
        let high = Self::cg_event_at(cg, 1000.0, 1000.0).locationInWindow();
        let slope_x = (high.x - low.x) / 1000.0;
        let slope_y = (high.y - low.y) / 1000.0;
        let want_x = (point.x - low.x) / slope_x;
        let want_y = (point.y - low.y) / slope_y;
        let event = Self::cg_event_at(cg, want_x, want_y);
        // SAFETY: valid event; the NSEvent copied the payload, so the CG reference ends.
        unsafe { CFRelease(cg) };
        Some(event)
    }

    /// Post a REAL click at the given CG point (global, top-left origin) through the window
    /// server (`CGEventPost` to the HID tap). A click into a background app's window is
    /// what makes macOS activate it, so this is the only reliable way for a spawned app
    /// to gain key status — cooperative activation denies `activateIgnoringOtherApps` for
    /// processes the user never interacted with. Only scripts marked
    /// `# needs: active-window` (user idle) ever run this.
    pub fn activate_click(&self, cg_x: f64, cg_y: f64) {
        let point = CGPoint { x: cg_x, y: cg_y };
        // SAFETY: plain CGEvent construction/posting; the events are +1 CFType references
        // released below. The point is in global top-left coordinates (converted by the
        // caller from the window frame).
        unsafe {
            let down = CGEventCreateMouseEvent(
                std::ptr::null(),
                CG_LEFT_MOUSE_DOWN,
                point,
                CG_MOUSE_BUTTON_LEFT,
            );
            if down.is_null() {
                tracing::warn!("could not create the activation click");
                return;
            }
            CGEventSetIntegerValueField(down, CG_MOUSE_CLICK_STATE, 1);
            CGEventPost(CG_HID_EVENT_TAP, down);
            CFRelease(down);
            let up = CGEventCreateMouseEvent(
                std::ptr::null(),
                CG_LEFT_MOUSE_UP,
                point,
                CG_MOUSE_BUTTON_LEFT,
            );
            if up.is_null() {
                return;
            }
            CGEventSetIntegerValueField(up, CG_MOUSE_CLICK_STATE, 1);
            CGEventPost(CG_HID_EVENT_TAP, up);
            CFRelease(up);
        }
    }

    /// Wrap a CGEvent as an NSEvent at the given CG location.
    fn cg_event_at(cg: *mut std::os::raw::c_void, x: f64, y: f64) -> Retained<NSEvent> {
        // SAFETY: valid event pointer; the selector exists on every macOS version and the
        // CGEvent pointer is only passed through, never messaged.
        unsafe {
            CGEventSetLocation(cg, x, y);
            let event = cg as *mut CGEvent;
            msg_send![NSEvent::class(), eventWithCGEvent: event]
        }
    }

    /// A drag: down, a few moved events, up. The intermediate moves make the whole path
    /// visible to view tracking and drop targeting.
    pub fn drag(&self, from: objc2_foundation::NSPoint, to: objc2_foundation::NSPoint) {
        self.mouse(NSEventType::LeftMouseDown, from, 1, 1.0);
        for step in 1..=5 {
            let t = step as f64 / 6.0;
            let point = objc2_foundation::NSPoint::new(
                from.x + (to.x - from.x) * t,
                from.y + (to.y - from.y) * t,
            );
            self.mouse(NSEventType::LeftMouseDragged, point, 1, 1.0);
        }
        self.mouse(NSEventType::LeftMouseUp, to, 1, 0.0);
    }

    /// Build and post one key event from `press`.
    fn post_key(&self, press: KeyPress) {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            press.kind,
            press.point,
            press.flags,
            self.tick(),
            self.window.get(),
            None,
            &press.characters,
            &press.ignoring,
            false,
            press.code,
        );
        self.post(event);
    }

    /// Press and release one chord.
    pub fn key(&self, chord: &Chord, point: objc2_foundation::NSPoint) {
        let (code, characters, ignoring) = key_parts(chord);
        let mut flags = chord_flags(chord);
        if is_function_key(&chord.key) {
            flags |= NSEventModifierFlags::Function;
        }
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            self.post_key(KeyPress {
                kind,
                point,
                flags,
                code,
                characters: objc2_foundation::NSString::from_str(&characters),
                ignoring: objc2_foundation::NSString::from_str(&ignoring),
            });
        }
    }

    /// Press and release one printable character (`type` builds on this). An uppercase
    /// letter is its own shifted key: without the flag the terminal derives the lowercase
    /// character from the code alone.
    pub fn character(&self, c: char, point: objc2_foundation::NSPoint) {
        let chord = Chord {
            command: false,
            shift: c.is_ascii_uppercase(),
            option: false,
            control: false,
            key: Key::Char(c),
        };
        self.key(&chord, point);
    }
}

#[cfg(test)]
mod tests {
    use super::super::script::{self, Command};
    use super::*;

    fn chord_for(spec: &str) -> Chord {
        script::parse_script(&format!("key {spec}"))
            .expect("valid")
            .pop()
            .map(|command| match command {
                Command::Key(chord) => chord,
                _ => panic!("not a key command"),
            })
            .expect("one command")
    }

    #[test]
    fn named_keys_have_codes_and_characters() {
        let checks = [
            ("return", 36u16, '\r'),
            ("escape", 53, '\u{1b}'),
            ("tab", 48, '\t'),
            ("delete", 51, '\u{7f}'),
            ("left", 123, '\u{f702}'),
            ("right", 124, '\u{f703}'),
            ("down", 125, '\u{f701}'),
            ("up", 126, '\u{f700}'),
            ("f12", 111, '\u{f70f}'),
        ];
        for (name, code, c) in checks {
            let (got_code, got, _) = key_parts(&chord_for(name));
            assert_eq!(got_code, code, "{name}");
            assert_eq!(got, c.to_string(), "{name}");
        }
        assert!(named_key("notakey").is_none());
    }

    #[test]
    fn an_uppercase_character_presses_the_shifted_key() {
        let shifted = Chord {
            command: false,
            shift: true,
            option: false,
            control: false,
            key: Key::Char('H'),
        };
        let plain = Chord {
            command: false,
            shift: false,
            option: false,
            control: false,
            key: Key::Char('h'),
        };
        let (code, characters, ignoring) = key_parts(&shifted);
        let (lower_code, lower_characters, lower_ignoring) = key_parts(&plain);
        assert_eq!(code, lower_code);
        assert_eq!(characters, "H");
        assert_eq!(ignoring, "h");
        assert_eq!(lower_characters, "h");
        assert_eq!(lower_ignoring, "h");
    }

    #[test]
    fn letters_and_digits_map_to_keycodes() {
        let checks = [
            ('a', 0x00),
            ('z', 0x06),
            ('q', 0x0C),
            ('t', 0x11),
            ('y', 0x10),
            ('u', 0x20),
            ('i', 0x22),
            ('o', 0x1F),
            ('p', 0x23),
            ('l', 0x25),
            ('j', 0x26),
            ('k', 0x28),
            ('n', 0x2D),
            ('m', 0x2E),
            ('1', 0x12),
            ('5', 0x17),
            ('9', 0x19),
            ('0', 0x1D),
        ];
        for (c, code) in checks {
            assert_eq!(plain_key(c), Some(code), "{c}");
        }
        assert_eq!(plain_key('A'), Some(0));
        assert!(plain_key('é').is_none());
    }

    #[test]
    fn shift_uppercases_the_characters() {
        let (code, characters, ignoring) = key_parts(&chord_for("shift+r"));
        assert_eq!(code, 15);
        assert_eq!(characters, "R");
        assert_eq!(ignoring, "r");
        let (_, characters, _) = key_parts(&chord_for("r"));
        assert_eq!(characters, "r");
    }

    #[test]
    fn shift_tab_is_backtab_like_a_real_event() {
        let (code, characters, ignoring) = key_parts(&chord_for("shift+tab"));
        assert_eq!(code, 48);
        assert_eq!(characters, "\u{19}");
        assert_eq!(ignoring, "\t");
        let (_, characters, _) = key_parts(&chord_for("tab"));
        assert_eq!(characters, "\t");
        // only Tab has a shifted character among the named keys
        let (_, characters, _) = key_parts(&chord_for("shift+return"));
        assert_eq!(characters, "\r");
    }

    #[test]
    fn function_class_keys_carry_the_function_bit() {
        for spec in ["tab", "shift+tab", "up", "f12"] {
            assert!(is_function_key(&chord_for(spec).key), "{spec}");
        }
        for spec in ["return", "escape", "delete", "space", "r"] {
            assert!(!is_function_key(&chord_for(spec).key), "{spec}");
        }
    }

    #[test]
    fn pressable_chords() {
        assert!(chord_is_pressable(&chord_for("cmd+shift+r")));
        assert!(chord_is_pressable(&chord_for("escape")));
        assert!(!chord_is_pressable(&chord_for("home2")));
    }
}
