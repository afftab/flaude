//! Small macOS helpers used by the controller: deferring work, URLs, alerts, appearance,
//! and the seam every effect that reaches past Flaude's own windows must go through
//! ([`run_external`]: open a URL or file, reveal in Finder, the system beep).

use crate::ghostty;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSBeep, NSWorkspace};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::path::PathBuf;
use std::time::Duration;
// The record of suppressed effects and the open counter exist in debug builds only.
#[cfg(debug_assertions)]
use std::sync::Mutex;
#[cfg(debug_assertions)]
use std::sync::atomic::{AtomicUsize, Ordering};

/// A closure that is only ever created, moved and run on the main thread.
struct MainOnly<F>(F);

// SAFETY: the wrapped closure is created on the main thread and executed on the main queue,
// which is the main thread; it is never touched from another thread.
unsafe impl<F> Send for MainOnly<F> {}

/// Run `work` on the main queue after the current call stack unwinds.
pub fn defer(work: impl FnOnce() + 'static) {
    let wrapped = MainOnly(work);
    dispatch2::DispatchQueue::main().exec_async(move || {
        let wrapped = wrapped;
        (wrapped.0)();
    });
}

/// Run `work` once on the main queue after `delay`. A one-shot, not a polling timer.
pub fn defer_after(delay: Duration, work: impl FnOnce() + 'static) {
    let Ok(when) = dispatch2::DispatchTime::try_from(delay) else {
        defer(work);
        return;
    };
    let wrapped = MainOnly(work);
    let queue = dispatch2::DispatchQueue::main();
    let scheduled = queue.after(when, move || {
        let wrapped = wrapped;
        (wrapped.0)();
    });
    if scheduled.is_err() {
        tracing::warn!("could not schedule deferred work");
    }
}

/// Quote `text` for a POSIX shell only if it needs it.
pub fn shell_quote(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

pub fn home_dir() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home),
        None => PathBuf::from("/"),
    }
}

/// `file:///a/b%20c` or a plain path → path.
pub fn parse_pwd(value: &str) -> PathBuf {
    let Some(rest) = value.strip_prefix("file://") else {
        return PathBuf::from(value);
    };
    // Strip an optional host component.
    let path = match rest.find('/') {
        Some(slash) => &rest[slash..],
        None => rest,
    };
    let encoded = NSString::from_str(path);
    match encoded.stringByRemovingPercentEncoding() {
        Some(decoded) => PathBuf::from(decoded.to_string()),
        None => PathBuf::from(path),
    }
}

/// Whether the system is currently in dark appearance (used for Ghostty's colour scheme).
pub fn system_is_dark(mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    let names = NSArray::from_slice(&[
        &*NSString::from_str("NSAppearanceNameAqua"),
        &*NSString::from_str("NSAppearanceNameDarkAqua"),
    ]);
    let best = app
        .effectiveAppearance()
        .bestMatchFromAppearancesWithNames(&names);
    match best {
        Some(name) => name.to_string() == "NSAppearanceNameDarkAqua",
        None => false,
    }
}

/// Modal OK/Cancel confirmation (runs on the main thread, outside libghostty callbacks).
/// `ok` is the default button: Return confirms.
pub fn confirm_alert(mtm: MainThreadMarker, title: &str, info: &str, ok: &str) -> bool {
    show_alert(mtm, title, info, ok, true)
}

/// Modal OK/Cancel alert. With `ok_default` the OK button answers to Return; otherwise
/// **Cancel** is the default button, so allowing always needs an explicit click.
pub fn show_alert(
    mtm: MainThreadMarker,
    title: &str,
    info: &str,
    ok: &str,
    ok_default: bool,
) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(info));
    alert.addButtonWithTitle(&NSString::from_str(ok));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    if !ok_default {
        make_cancel_default(&alert);
    }
    alert.runModal() == NSAlertFirstButtonReturn
}

/// Move the Return key from the first button to Cancel.
fn make_cancel_default(alert: &NSAlert) {
    let buttons = alert.buttons();
    if buttons.count() < 2 {
        return;
    }
    let ok = buttons.objectAtIndex(0);
    let cancel = buttons.objectAtIndex(1);
    ok.setKeyEquivalent(&NSString::from_str(""));
    cancel.setKeyEquivalent(&NSString::from_str("\r"));
}

/// Schemes opened without asking.
const DIRECT_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// What to do with a URL the terminal asked to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlDecision {
    /// Open directly: `http`, `https` or `mailto`.
    Open,
    /// Ask first, naming the full target: every other scheme (`file`, app schemes), a bare
    /// path, or anything macOS cannot parse as a URL.
    Confirm,
    /// Nothing to open.
    Reject,
}

/// Decide how `url` may be opened. Only the web and mail schemes open without a prompt.
pub fn url_decision(url: &str) -> UrlDecision {
    if url.trim().is_empty() {
        return UrlDecision::Reject;
    }
    let parsed = NSURL::URLWithString(&NSString::from_str(url));
    let scheme = parsed.and_then(|u| u.scheme()).map(|s| s.to_string());
    let direct = scheme.is_some_and(|s| {
        DIRECT_SCHEMES
            .iter()
            .any(|allowed| s.eq_ignore_ascii_case(allowed))
    });
    if direct {
        UrlDecision::Open
    } else {
        UrlDecision::Confirm
    }
}

/// How many times [`open_url`] started. Debug builds only: on a suppressed launch ([]
/// [`external_effects_suppressed`]) the open counts itself and the seam records it instead
/// of asking or opening anything, so the input driver can prove that the open waits for
/// the libghostty callback stack (`open-url`, `expect-open-url`).
#[cfg(debug_assertions)]
pub(crate) static OPEN_URL_STARTED: AtomicUsize = AtomicUsize::new(0);

/// The counter's current value (debug builds only, read by the input driver).
#[cfg(debug_assertions)]
pub(crate) fn open_url_started() -> usize {
    OPEN_URL_STARTED.load(Ordering::Relaxed)
}

/// Which kind of outside-visible effect [`run_external`] is asked to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExternalKind {
    /// Open a URL or a file with its default handler.
    Open,
    /// Reveal a path in Finder, selecting it.
    Reveal,
    /// The system alert sound.
    Beep,
}

impl ExternalKind {
    /// The name the debug record and the driver's `expect-opened` use.
    #[cfg(debug_assertions)]
    fn as_str(self) -> &'static str {
        match self {
            ExternalKind::Open => "open",
            ExternalKind::Reveal => "reveal",
            ExternalKind::Beep => "beep",
        }
    }
}

/// A suppressed external request: the effect kind and its target, oldest first.
#[cfg(debug_assertions)]
struct RecordedEffect {
    kind: &'static str,
    target: String,
}

/// The requests the seam suppressed this launch (debug builds only). The input driver's
/// `expect-opened` asserts on it; nothing here exists in release builds.
#[cfg(debug_assertions)]
static RECORDED_EFFECTS: Mutex<Vec<RecordedEffect>> = Mutex::new(Vec::new());

/// Whether this debug launch must not touch the user's desktop: the input driver runs it
/// (`FLAUDE_DEBUG_INPUT`), or its runner asked for suppression itself
/// (`FLAUDE_DEBUG_NO_OPEN`). A driven launch must never open, reveal, beep or notify on
/// the owner's machine (SPEC §11.4).
#[cfg(debug_assertions)]
pub(crate) fn external_effects_suppressed() -> bool {
    let driven = std::env::var_os(crate::debug_input::INPUT_SCRIPT_ENV).is_some();
    driven || std::env::var_os("FLAUDE_DEBUG_NO_OPEN").is_some()
}

/// The suppressed requests recorded so far, oldest first, as `(kind, target)` pairs
/// (debug builds only, read by the input driver's `expect-opened`).
#[cfg(debug_assertions)]
pub(crate) fn recorded_effects() -> Vec<(String, String)> {
    RECORDED_EFFECTS
        .lock()
        .expect("external-effect record mutex")
        .iter()
        .map(|effect| (effect.kind.to_string(), effect.target.clone()))
        .collect()
}

/// Record one suppressed request so the driver can assert it (`expect-opened`).
#[cfg(debug_assertions)]
fn record_external(kind: ExternalKind, target: &str) {
    let mut recorded = RECORDED_EFFECTS
        .lock()
        .expect("external-effect record mutex");
    tracing::info!("external effect suppressed: {} {target}", kind.as_str());
    recorded.push(RecordedEffect {
        kind: kind.as_str(),
        target: target.to_string(),
    });
}

/// Run one effect that reaches past Flaude's own windows: opening a URL or file,
/// revealing a path in Finder, the system beep. Every such call must go through here. On
/// a suppressed debug launch ([`external_effects_suppressed`]) the request is recorded
/// ([`recorded_effects`]) instead of run; release builds always run it, and contain
/// neither the record nor the environment reads.
#[cfg(debug_assertions)]
pub(crate) fn run_external(kind: ExternalKind, target: &str, run: impl FnOnce()) {
    if external_effects_suppressed() {
        record_external(kind, target);
        return;
    }
    run();
}

/// Release half of [`run_external`]: always run the effect. The record does not exist.
#[cfg(not(debug_assertions))]
pub(crate) fn run_external(kind: ExternalKind, target: &str, run: impl FnOnce()) {
    let _ = (kind, target);
    run();
}

/// Open a URL, or a plain (possibly `~`-relative) path, with the default handler. `http`,
/// `https` and `mailto` open directly; anything else asks first, naming the full target, and
/// Cancel is the default button (SPEC §4.4).
pub fn open_url(url: &str) {
    #[cfg(debug_assertions)]
    if external_effects_suppressed() {
        OPEN_URL_STARTED.fetch_add(1, Ordering::Relaxed);
    }
    run_external(ExternalKind::Open, url, || {
        let text = NSString::from_str(url);
        let parsed = NSURL::URLWithString(&text).filter(|u| u.scheme().is_some());
        let Some(target) = parsed.or_else(|| {
            (url_decision(url) != UrlDecision::Reject)
                .then(|| NSURL::fileURLWithPath(&text.stringByExpandingTildeInPath()))
        }) else {
            return;
        };
        if url_decision(url) == UrlDecision::Confirm && !confirm_open(url) {
            return;
        }
        NSWorkspace::sharedWorkspace().openURL(&target);
    });
}

/// Ask before opening a target that is not http/https/mailto.
fn confirm_open(url: &str) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let info = format!("The terminal wants to open:\n\n{url}");
    show_alert(mtm, "Open this link?", &info, "Open", false)
}

pub fn open_config() {
    let path = ghostty::App::config_path();
    if !path.is_empty() {
        open_local_file(std::path::Path::new(&path));
    }
}

/// Open a local file with its default handler without asking. Only for paths Flaude picked
/// itself (its own `config.toml`, the Ghostty config), never for terminal output.
pub fn open_local_file(path: &std::path::Path) {
    let target = path.display().to_string();
    run_external(ExternalKind::Open, &target, || {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&target));
        NSWorkspace::sharedWorkspace().openURL(&url);
    });
}

/// Reveal `path` in Finder and select it (the context menu's "Reveal in Finder", §3.4.7).
pub fn reveal_in_finder(path: &std::path::Path) {
    let target = path.display().to_string();
    run_external(ExternalKind::Reveal, &target, || {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&target));
        let urls = NSArray::from_slice(&[&*url]);
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
    });
}

/// The system alert sound (⌘J with no tab that needs input). Suppressed on a driven
/// debug launch, so a test run stays silent on the user's desk.
pub fn system_beep() {
    run_external(ExternalKind::Beep, "system alert sound", || {
        NSBeep();
    });
}

unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
}

pub fn set_secure_input(on: bool) {
    // SAFETY: Carbon calls without preconditions; callers track the on/off state.
    unsafe {
        if on {
            EnableSecureEventInput();
        } else {
            DisableSecureEventInput();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn plain_paths_pass_through() {
        assert_eq!(parse_pwd("/tmp/a"), PathBuf::from("/tmp/a"));
    }

    #[test]
    fn file_urls_drop_host_and_decode() {
        assert_eq!(parse_pwd("file://host/a%20b/c"), PathBuf::from("/a b/c"));
        assert_eq!(parse_pwd("file:///x"), PathBuf::from("/x"));
    }

    #[test]
    fn web_and_mail_links_open_directly() {
        assert_eq!(url_decision("https://example.com/a?b=1"), UrlDecision::Open);
        assert_eq!(url_decision("http://example.com"), UrlDecision::Open);
        assert_eq!(url_decision("mailto:a@b.c"), UrlDecision::Open);
        assert_eq!(url_decision("HTTPS://example.com"), UrlDecision::Open);
    }

    #[test]
    fn every_other_target_asks_first() {
        assert_eq!(url_decision("file:///etc/passwd"), UrlDecision::Confirm);
        assert_eq!(
            url_decision("file:///Applications/System.app"),
            UrlDecision::Confirm
        );
        assert_eq!(url_decision("ssh://host.example"), UrlDecision::Confirm);
        assert_eq!(url_decision("myapp://do?thing=1"), UrlDecision::Confirm);
        // a bare path is opened as a file, so it asks too
        assert_eq!(url_decision("/tmp/report.pdf"), UrlDecision::Confirm);
        assert_eq!(url_decision("~/Documents"), UrlDecision::Confirm);
        // a scheme that merely starts like an allowed one is not allowed
        assert_eq!(url_decision("httpsevil://x"), UrlDecision::Confirm);
    }

    #[test]
    fn nothing_to_open() {
        assert_eq!(url_decision(""), UrlDecision::Reject);
        assert_eq!(url_decision("   "), UrlDecision::Reject);
    }

    /// The seam is the only place allowed to open, reveal, launch or play a sound
    /// (SPEC §11.4): scan the crate's sources for direct calls and fail naming the file,
    /// so a new call site cannot bring the test runs' desktop effects back.
    #[test]
    fn external_effects_live_only_in_the_seam() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let forbidden = [
            ("openURL(", "NSWorkspace openURL"),
            ("activateFileViewerSelecting", "Finder reveal"),
            ("openApplication", "NSWorkspace openApplication"),
            ("Command::new(\"open\")", "the `open` CLI"),
            ("NSSound", "NSSound"),
        ];
        let mut offenders = Vec::new();
        scan_for_effects(
            &src,
            &src,
            &forbidden,
            "controller/platform.rs",
            &mut offenders,
        );
        assert!(
            offenders.is_empty(),
            "external effects outside the seam (controller/platform.rs):\n{}",
            offenders.join("\n")
        );
    }

    /// Collect `relative-path: what (pattern)` for every `.rs` file under `dir` (walked
    /// recursively) containing a forbidden pattern, except the seam itself (`seam_rel`,
    /// relative to `root`).
    fn scan_for_effects(
        dir: &Path,
        root: &Path,
        forbidden: &[(&str, &str)],
        seam_rel: &str,
        offenders: &mut Vec<String>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            offenders.push(format!("cannot read {}", dir.display()));
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                scan_for_effects(&path, root, forbidden, seam_rel, offenders);
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                offenders.push(format!("cannot place {}", path.display()));
                continue;
            };
            if relative.to_string_lossy() == seam_rel {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                offenders.push(format!("cannot read {}", path.display()));
                continue;
            };
            record_hits(&text, forbidden, &relative.display().to_string(), offenders);
        }
    }

    /// Append an offender line for every forbidden pattern found in `text`.
    fn record_hits(
        text: &str,
        forbidden: &[(&str, &str)],
        label: &str,
        offenders: &mut Vec<String>,
    ) {
        for (pattern, what) in forbidden {
            if !text.contains(pattern) {
                continue;
            }
            offenders.push(format!("{label}: {what} ({pattern:?})"));
        }
    }
}
