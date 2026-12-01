//! System clipboard access and confirmation prompts (SPEC §4.4, §6.4).
//!
//! Prompts are never shown inside a libghostty callback: the callers in
//! `ghostty::callbacks` defer to the main queue first, and [`ConfirmGate`] keeps at most one
//! confirmation pending at a time.

use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypeString,
};
use objc2_foundation::{NSString, NSURL};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::tabs::TabId;

/// Longest preview shown in a confirmation before it is cut.
const PREVIEW_CHARS: usize = 600;

/// What a clipboard request asks the user to allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    UnsafePaste,
    Osc52Read,
    Osc52Write,
    KittyRead,
    KittyWrite,
}

impl ConfirmKind {
    /// Title, explanation and the allowing button's label.
    fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            ConfirmKind::UnsafePaste => (
                "Warning: potentially unsafe paste",
                "Pasting this text into the terminal may execute commands. Only paste text you trust.",
                "Paste",
            ),
            ConfirmKind::Osc52Read => (
                "Authorize clipboard read",
                "A program running in the terminal wants to read your clipboard (OSC 52).",
                "Allow",
            ),
            ConfirmKind::Osc52Write => (
                "Authorize clipboard write",
                "A program running in the terminal wants to write to your clipboard (OSC 52).",
                "Allow",
            ),
            ConfirmKind::KittyRead => (
                "Authorize clipboard read",
                "A program running in the terminal wants to read your clipboard (Kitty clipboard protocol).",
                "Allow",
            ),
            ConfirmKind::KittyWrite => (
                "Authorize clipboard write",
                "A program running in the terminal wants to write to your clipboard (Kitty clipboard protocol).",
                "Allow",
            ),
        }
    }
}

/// The read request waiting for the user's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingRead {
    pub tab: TabId,
    pub state: usize,
}

/// One clipboard confirmation at a time (SPEC §4.4). A modal prompt services the main queue,
/// so a nested libghostty tick can deliver a second request while the first is still up; such
/// a request is denied instead of stacking a second prompt.
#[derive(Debug, Default)]
pub struct ConfirmGate {
    pending_read: Option<PendingRead>,
    write_pending: bool,
}

impl ConfirmGate {
    /// Reserve the slot for the read request `tab`/`state`; `false` when a confirmation is pending.
    pub fn enter_read(&mut self, tab: TabId, state: usize) -> bool {
        if self.busy() {
            return false;
        }
        self.pending_read = Some(PendingRead { tab, state });
        true
    }

    /// Reserve the slot for a clipboard write confirmation; `false` when one is pending.
    pub fn enter_write(&mut self) -> bool {
        if self.busy() {
            return false;
        }
        self.write_pending = true;
        true
    }

    /// The pending read request of `tab`, without freeing the slot: the prompt is about to
    /// run, and the slot must stay occupied until it is answered (SPEC §4.4) so a nested
    /// request is refused and a closing surface can still deny this one.
    pub fn peek_read(&self, tab: TabId) -> Option<PendingRead> {
        let pending = self.pending_read?;
        (pending.tab == tab).then_some(pending)
    }

    /// Take the read request of `tab` waiting for the user, freeing the slot; `None` if there
    /// is none, or the pending one belongs to another tab.
    pub fn take_read(&mut self, tab: TabId) -> Option<PendingRead> {
        if self.pending_read.map(|p| p.tab) != Some(tab) {
            return None;
        }
        let taken = self.pending_read.take();
        self.write_pending = false;
        taken
    }

    /// Free the slot after a write confirmation was answered.
    pub fn leave_write(&mut self) {
        self.write_pending = false;
    }

    fn busy(&self) -> bool {
        self.pending_read.is_some() || self.write_pending
    }
}

static GATE: Mutex<ConfirmGate> = Mutex::new(ConfirmGate {
    pending_read: None,
    write_pending: false,
});

fn gate() -> MutexGuard<'static, ConfirmGate> {
    GATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the read request `tab`/`state` may show its prompt (see [`ConfirmGate`]).
pub fn enter_read(tab: TabId, state: usize) -> bool {
    gate().enter_read(tab, state)
}

/// Whether a clipboard write may show its prompt (see [`ConfirmGate`]).
pub fn enter_write() -> bool {
    gate().enter_write()
}

/// Take the read request of `tab` waiting for the user, if it is the pending one.
pub fn take_read(tab: TabId) -> Option<PendingRead> {
    gate().take_read(tab)
}

/// The pending read request of `tab`, without freeing the slot (see [`ConfirmGate::peek_read`]).
pub fn pending_read_for(tab: TabId) -> Option<PendingRead> {
    gate().peek_read(tab)
}

/// The deferred prompt for a read request, in the one order that keeps the gate closed
/// (SPEC §4.4): the request must still be pending (a surface that closed while this block
/// was queued denied it already — nothing left to ask), then the modal runs with the slot
/// still occupied (a nested request is refused by `enter_read`, and a close can deny this
/// one through [`take_read`]), and only after the answer is the slot freed and the request
/// completed or denied. The lock is never held across `ask` (the modal services the main
/// queue, and a nested request locks the same gate on this thread).
pub fn resolve_pending_read(
    tab: TabId,
    kind: ConfirmKind,
    text: Option<String>,
    ask: impl FnOnce(ConfirmKind, &str) -> bool,
    finish: impl FnOnce(PendingRead, Option<String>),
) {
    if pending_read_for(tab).is_none() {
        return;
    }
    let allowed = text.filter(|text| ask(kind, text));
    let Some(pending) = take_read(tab) else {
        return;
    };
    finish(pending, allowed);
}

/// Free the slot after a write confirmation was answered.
pub fn leave_write() {
    gate().leave_write();
}

/// Shell-escape a path the way a terminal drop would.
pub fn shell_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\ ()[]{}<>\"'`!#$&;|*?\t".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Text of one pasteboard item: a copied file becomes its escaped path, else its string.
fn item_text(item: &NSPasteboardItem) -> Option<String> {
    // SAFETY: the statics are valid pasteboard type constants.
    let (file_url, string) = unsafe {
        (
            item.stringForType(NSPasteboardTypeFileURL),
            item.stringForType(NSPasteboardTypeString),
        )
    };
    if let Some(url_text) = file_url {
        let path = NSURL::URLWithString(&url_text).and_then(|url| url.path())?;
        return Some(shell_escape(&path.to_string()));
    }
    string.map(|text| text.to_string())
}

/// Text on `pasteboard`. With `opinionated`, copied/dropped files become shell-escaped paths
/// joined by spaces (like Ghostty.app's `getOpinionatedStringContents`); otherwise only the
/// plain string is read.
pub fn pasteboard_text(pasteboard: &NSPasteboard, opinionated: bool) -> Option<String> {
    if !opinionated {
        // SAFETY: valid pasteboard type constant.
        let string = unsafe { pasteboard.stringForType(NSPasteboardTypeString) };
        return string.map(|text| text.to_string());
    }
    let items = pasteboard.pasteboardItems()?;
    let parts: Vec<String> = items.iter().filter_map(|item| item_text(&item)).collect();
    if parts.is_empty() {
        return None;
    }
    Some(parts.join(" "))
}

/// Read the general pasteboard as text; `paste` selects the opinionated file-path handling.
pub fn read_text(paste: bool) -> Option<String> {
    pasteboard_text(&NSPasteboard::generalPasteboard(), paste)
}

/// The MIME types currently on the general pasteboard (for a clipboard listing request).
pub fn pasteboard_types() -> Vec<String> {
    NSPasteboard::generalPasteboard()
        .types()
        .map(|types| types.iter().map(|t| t.to_string()).collect())
        .unwrap_or_default()
}

/// Write text to the general pasteboard. Returns whether the system accepted it.
pub fn write_text(text: &str) -> bool {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    let ns = NSString::from_str(text);
    // SAFETY: valid pasteboard type constant.
    unsafe { pb.setString_forType(&ns, NSPasteboardTypeString) }
}

/// The text shown in a prompt: the first [`PREVIEW_CHARS`] characters, and when the text is
/// longer an explicit note of how much is hidden and how many lines it has, so a harmful tail
/// never passes for the whole text.
pub fn preview(text: &str) -> String {
    let total = text.chars().count();
    if total <= PREVIEW_CHARS {
        return text.to_string();
    }
    let shown: String = text.chars().take(PREVIEW_CHARS).collect();
    let hidden = total - PREVIEW_CHARS;
    let (lines, line_word) = match text.lines().count() {
        1 => (1, "line"),
        n => (n, "lines"),
    };
    format!("{shown}\n\n[... {hidden} more characters not shown; {lines} {line_word} in total]")
}

/// Modal confirmation. Must run on the main thread, outside any libghostty callback (every
/// caller defers to the main queue first, SPEC §4.4). **Cancel** is the default button: Return
/// declines, allowing needs an explicit click. The text is shown through [`preview`], which
/// never hides truncation.
pub fn confirm(kind: ConfirmKind, text: &str) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let (title, info, ok) = kind.words();
    let body = format!("{info}\n\n{}", preview(text));
    crate::controller::platform::show_alert(mtm, title, &body, ok, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_shell_metacharacters() {
        assert_eq!(shell_escape("/a b/c(1).txt"), "/a\\ b/c\\(1\\).txt");
        assert_eq!(shell_escape("plain"), "plain");
        assert_eq!(shell_escape("it's $HOME"), "it\\'s\\ \\$HOME");
        assert_eq!(shell_escape("naïve/日本語.txt"), "naïve/日本語.txt");
        assert_eq!(shell_escape(""), "");
    }

    fn tab(n: u8) -> TabId {
        TabId(uuid::Uuid::from_bytes([n; 16]))
    }

    #[test]
    fn one_confirmation_at_a_time() {
        let mut gate = ConfirmGate::default();
        assert!(gate.enter_read(tab(1), 0x10));
        // a second request, read or write, is denied while the first is pending
        assert!(!gate.enter_read(tab(2), 0x20));
        assert!(!gate.enter_write());
        // taking another tab's request never frees the slot
        assert_eq!(gate.take_read(tab(2)), None);
        assert!(!gate.enter_write());
        // the pending request is handed out exactly once
        assert_eq!(
            gate.take_read(tab(1)),
            Some(PendingRead {
                tab: tab(1),
                state: 0x10
            })
        );
        assert!(gate.enter_write());
        assert!(!gate.enter_read(tab(3), 0x30));
        gate.leave_write();
        assert!(gate.enter_read(tab(3), 0x30));
    }

    /// The real call order of a read confirmation (SPEC §4.4): the callback reserves the
    /// slot, the prompt shows while the slot is still taken, and only the answer frees it.
    #[test]
    fn the_read_slot_stays_taken_while_the_prompt_shows() {
        let mut gate = ConfirmGate::default();
        // the callback reserved the slot
        assert!(gate.enter_read(tab(1), 0x10));
        // the deferred block peeks before asking: the request is still there
        assert_eq!(
            gate.peek_read(tab(1)),
            Some(PendingRead {
                tab: tab(1),
                state: 0x10
            })
        );
        // while the modal is up, the slot is still occupied: a nested request (another
        // tab's read, or a write) is refused instead of stacking a second prompt
        assert!(!gate.enter_read(tab(2), 0x20));
        assert!(!gate.enter_write());
        // after the answer the slot is freed exactly once, for the right request
        assert_eq!(
            gate.take_read(tab(1)),
            Some(PendingRead {
                tab: tab(1),
                state: 0x10
            })
        );
        assert_eq!(gate.take_read(tab(1)), None);
        assert!(gate.enter_write());
    }

    /// A request whose surface closed while the prompt block was queued was denied by the
    /// close already: the state machine must not ask (or finish) anything for it.
    #[test]
    fn an_already_denied_request_is_never_prompted() {
        let id = tab(9);
        // the callback reserved the slot, then the close denied it
        assert!(enter_read(id, 0x90));
        assert!(take_read(id).is_some());
        let mut asked = false;
        let mut finished = false;
        resolve_pending_read(
            id,
            ConfirmKind::Osc52Read,
            Some("clipboard text".to_string()),
            |_, _| {
                asked = true;
                true
            },
            |_, _| {
                finished = true;
            },
        );
        assert!(!asked, "no prompt for an already denied request");
        assert!(!finished, "nothing left to finish");
        // the gate is free again
        assert!(enter_write());
        leave_write();
    }

    /// The happy path end to end through the state machine: the prompt runs (with the
    /// slot taken), the answer is delivered to `finish` exactly once, and the slot frees.
    #[test]
    fn the_answer_reaches_finish_exactly_once() {
        let id = tab(4);
        assert!(enter_read(id, 0x40));
        let mut finished = Vec::new();
        resolve_pending_read(
            id,
            ConfirmKind::KittyRead,
            Some("text".to_string()),
            |kind, text| {
                // the modal is up: the slot is still taken, nested requests are refused
                assert!(!enter_write());
                assert_eq!(pending_read_for(id).map(|p| p.state), Some(0x40));
                kind == ConfirmKind::KittyRead && text == "text"
            },
            |pending, answer| finished.push((pending, answer)),
        );
        assert_eq!(
            finished,
            vec![(
                PendingRead {
                    tab: id,
                    state: 0x40
                },
                Some("text".to_string())
            )]
        );
        // declined text (the user said no) finishes with `None`, i.e. a deny
        assert!(enter_read(id, 0x41));
        let mut answers = Vec::new();
        resolve_pending_read(
            id,
            ConfirmKind::Osc52Read,
            Some("text".to_string()),
            |_, _| false,
            |pending, answer| answers.push((pending.state, answer)),
        );
        assert_eq!(answers, vec![(0x41, None)]);
        assert!(enter_write(), "the slot is free after the declined prompt");
        leave_write();
    }

    #[test]
    fn a_short_text_is_shown_whole() {
        assert_eq!(preview("rm -rf /\n"), "rm -rf /\n");
    }

    #[test]
    fn a_long_text_says_how_much_is_hidden() {
        let text = format!("{}\nrm -rf ~", "x".repeat(700));
        let shown = preview(&text);
        let hidden = text.chars().count() - PREVIEW_CHARS;
        assert!(shown.starts_with(&"x".repeat(600)));
        assert!(shown.ends_with(&format!(
            "[... {hidden} more characters not shown; 2 lines in total]"
        )));
        // the hidden tail itself is not in the preview
        assert!(!shown.contains("rm -rf"));
        // counting is by characters, not bytes
        let wide = "日".repeat(601);
        assert!(preview(&wide).ends_with("[... 1 more characters not shown; 1 line in total]"));
    }
}
