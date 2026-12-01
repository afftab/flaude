//! Identity of the current keyboard input source, to notice layout switches (SPEC §6.2).
//!
//! Some key combinations (e.g. ⌃Space) switch the input source. Ghostty.app swallows such a
//! key instead of sending it to the terminal; this is the cheap comparison it needs.

use objc2_core_foundation::{CFRetained, CFString, CFType};
use std::ffi::c_void;
use std::ptr::NonNull;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn TISCopyCurrentKeyboardInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *const c_void;
    static kTISPropertyInputSourceID: *const c_void;
}

unsafe extern "C" {
    fn CFEqual(a: *const c_void, b: *const c_void) -> u8;
}

/// The input source identifier (`com.apple.keylayout.US`, …) of the current keyboard.
pub struct LayoutId(CFRetained<CFString>);

impl LayoutId {
    pub fn current() -> Option<LayoutId> {
        // SAFETY: TIS calls are main-thread safe here; the copied source is released below and
        // the property string is retained before that.
        unsafe {
            let source = NonNull::new(TISCopyCurrentKeyboardInputSource())?;
            let property = TISGetInputSourceProperty(source.as_ptr(), kTISPropertyInputSourceID);
            let retained = NonNull::new(property as *mut CFString).map(|id| CFRetained::retain(id));
            // Balance the "Copy" above.
            drop(CFRetained::from_raw(source.cast::<CFType>()));
            retained.map(LayoutId)
        }
    }

    pub fn is_same_as(&self, other: &LayoutId) -> bool {
        let left = &*self.0 as *const CFString as *const c_void;
        let right = &*other.0 as *const CFString as *const c_void;
        // SAFETY: both pointers are live CFStrings.
        unsafe { CFEqual(left, right) != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_layout_is_stable_between_calls() {
        let (Some(first), Some(second)) = (LayoutId::current(), LayoutId::current()) else {
            return; // no input source available (headless CI)
        };
        assert!(first.is_same_as(&second));
    }
}
