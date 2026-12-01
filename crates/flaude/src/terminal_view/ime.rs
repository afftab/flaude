//! Marked text (IME preedit) and committed text handling for `TerminalView` (SPEC §6.2).

use super::TerminalView;
use ghostty_sys as sys;
use objc2::DefinedClass;
use objc2::MainThreadOnly;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSAttributedString, NSString};

const LEAD_SURROGATES: std::ops::Range<u16> = 0xD800..0xDC00;
const TRAIL_SURROGATES: std::ops::Range<u16> = 0xDC00..0xE000;

/// Read the text out of an `NSString` / `NSAttributedString` argument.
pub(super) fn any_to_string(obj: &AnyObject) -> String {
    if let Some(attributed) = obj.downcast_ref::<NSAttributedString>() {
        attributed.string().to_string()
    } else if let Some(string) = obj.downcast_ref::<NSString>() {
        string.to_string()
    } else {
        String::new()
    }
}

impl TerminalView {
    /// Push the marked text to libghostty as preedit; clear it when `clear_if_needed`.
    pub(super) fn sync_preedit(&self, clear_if_needed: bool) {
        let Some(surface) = self.surface() else {
            return;
        };
        let marked = self.ivars().marked_text.borrow();
        if !marked.is_empty() {
            surface.preedit(Some(&marked));
        } else if clear_if_needed {
            surface.preedit(None);
        }
    }

    pub(super) fn has_marked_text_impl(&self) -> bool {
        !self.ivars().marked_text.borrow().is_empty()
    }

    pub(super) fn unmark_text_impl(&self) {
        if self.has_marked_text_impl() {
            self.ivars().marked_text.borrow_mut().clear();
            self.sync_preedit(true);
        }
    }

    /// `insertText:replacementRange:`: accumulate inside a keyDown, otherwise send as key events.
    pub(super) fn insert_text_impl(&self, string: &AnyObject) {
        // We must have an associated event.
        if NSApplication::sharedApplication(self.mtm())
            .currentEvent()
            .is_none()
        {
            return;
        }
        let Some(text) = self.committed_string(string) else {
            return;
        };
        // If insertText is called, our preedit must be over.
        self.unmark_text_impl();
        if self.accumulate(&text) {
            return;
        }
        // Committed text outside a key event (IME, dictation) is a key event, never a paste.
        if !text.is_empty() {
            self.committed_text_action(sys::GHOSTTY_ACTION_PRESS, &text);
        }
    }

    /// Append to the keyDown accumulator. Returns `false` when not inside a keyDown.
    /// Empty text (a surrogate half still waiting for its other half) is not a key: nothing
    /// is pushed, so no stray press reaches libghostty.
    fn accumulate(&self, text: &str) -> bool {
        let mut accumulator = self.ivars().key_text_accumulator.borrow_mut();
        match accumulator.as_mut() {
            Some(list) => {
                if !text.is_empty() {
                    list.push(text.to_string());
                }
                true
            }
            None => false,
        }
    }

    /// The string to commit, joining UTF-16 surrogate halves that some IMEs deliver separately.
    fn committed_string(&self, obj: &AnyObject) -> Option<String> {
        if let Some(attributed) = obj.downcast_ref::<NSAttributedString>() {
            return Some(attributed.string().to_string());
        }
        let ns = obj.downcast_ref::<NSString>()?;
        let unit = (ns.length() == 1).then(|| ns.characterAtIndex(0));
        let lead = &self.ivars().lead_surrogate;
        let (next_lead, text) = committed_unit(lead.get(), unit, || ns.to_string());
        lead.set(next_lead);
        Some(text)
    }
}

/// What one `insertText:` commits, given the lead surrogate remembered from the previous
/// unit (if any): the new lead to remember and the text to send. A lone lead half commits
/// nothing yet; a trail half is joined with the remembered lead (an orphan trail commits
/// nothing either, rather than a replacement character).
fn committed_unit(
    lead: Option<u16>,
    unit: Option<u16>,
    whole: impl FnOnce() -> String,
) -> (Option<u16>, String) {
    match unit {
        Some(u) if LEAD_SURROGATES.contains(&u) => (Some(u), String::new()),
        Some(u) if TRAIL_SURROGATES.contains(&u) => {
            let text = lead
                .map(|l| String::from_utf16_lossy(&[l, u]))
                .unwrap_or_default();
            (None, text)
        }
        _ => (None, whole()),
    }
}

#[cfg(test)]
mod tests {
    use super::committed_unit;

    #[test]
    fn surrogate_halves_are_joined_and_half_a_pair_commits_nothing() {
        // 😀 is D83D DE00 in UTF-16
        let (lead, text) = committed_unit(None, Some(0xD83D), || "x".into());
        assert_eq!((lead, text.as_str()), (Some(0xD83D), ""));
        let (lead, text) = committed_unit(lead, Some(0xDE00), || "x".into());
        assert_eq!(lead, None);
        assert_eq!(text, "\u{1F600}");
        // a trail half with no lead in front of it commits nothing, not U+FFFD
        let (lead, text) = committed_unit(None, Some(0xDE00), || "x".into());
        assert_eq!((lead, text.as_str()), (None, ""));
        // any other unit is the text itself and forgets a stale lead
        let (lead, text) = committed_unit(Some(0xD83D), Some(b'a' as u16), || "a".into());
        assert_eq!((lead, text.as_str()), (None, "a"));
        // a multi-unit string is taken whole
        let (lead, text) = committed_unit(None, None, || "ab".into());
        assert_eq!((lead, text.as_str()), (None, "ab"));
    }
}
