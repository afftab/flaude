//! `extern "C"` trampolines (SPEC §4.4) and parsing of raw actions into [`Action`].
//!
//! Every trampoline catches panics (never unwind into Zig) and re-dispatches to
//! the main-thread controller in `crate::controller`.

use super::app::schedule_tick;
use crate::tabs::TabId;
use ghostty_sys as sys;
use std::ffi::{CStr, CString, c_void};
use std::os::raw::c_char;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Where an action is aimed.
#[derive(Clone, Copy, Debug)]
pub enum Target {
    App,
    /// A surface; `None` if its tab is unknown (already closed).
    Surface(Option<TabId>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseTabMode {
    This,
    Other,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GotoTab {
    Previous,
    Next,
    Last,
    Index(usize), // 1-based
}

#[derive(Clone, Debug)]
pub enum Action {
    Quit,
    NewTab,
    CloseTab(CloseTabMode),
    GotoTab(GotoTab),
    MoveTab(isize),
    Render,
    SetTitle(String),
    SetTabTitle(String),
    Pwd(String),
    MouseShape(u32),
    MouseVisible(bool),
    MouseOverLink(Option<String>),
    OpenUrl(String),
    RingBell,
    ShowChildExited {
        code: u32,
    },
    DesktopNotification {
        title: String,
        body: String,
    },
    ProgressReport {
        state: u32,
    },
    CommandFinished,
    /// The shell printed a prompt mark (OSC 133 B/I): shell integration is active.
    ShellReady,
    CellSize,
    /// libghostty applied a new config (pointer valid only during the callback).
    ConfigChange(usize),
    ReloadConfig {
        soft: bool,
    },
    OpenConfig,
    SecureInput(Option<bool>), // Some(on) / None = toggle
    RendererHealth {
        healthy: bool,
    },
    StartSearch(String),
    EndSearch,
    SearchTotal(i64),
    SearchSelected(i64),
    Ignored(u32),
}

/// Run `f`, converting a panic into `default` (logged).
fn guard<R>(name: &str, default: R, f: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => {
            tracing::error!("panic in ghostty callback `{name}` (suppressed)");
            default
        }
    }
}

/// Decode the surface userdata (a boxed `TabId`) of `surface`.
fn tab_of_surface(surface: sys::ghostty_surface_t) -> Option<TabId> {
    if surface.is_null() {
        return None;
    }
    // SAFETY: the surface is live while its action is delivered; its userdata is the
    // `Box<TabId>` installed in `Surface::new` and stays valid until the surface is freed.
    unsafe { tab_from_userdata(sys::ghostty_surface_userdata(surface)) }
}

/// # Safety
/// `ud` must be null or the `Box<TabId>` pointer installed as surface userdata.
unsafe fn tab_from_userdata(ud: *mut c_void) -> Option<TabId> {
    if ud.is_null() {
        None
    } else {
        // SAFETY: per the function contract.
        Some(unsafe { *(ud as *const TabId) })
    }
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: caller passes a NUL-terminated string valid for this call.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

pub(super) unsafe extern "C" fn wakeup_cb(_ud: *mut c_void) {
    // Any thread: only post to the main queue (coalesced).
    let _ = catch_unwind(schedule_tick);
}

pub(super) unsafe extern "C" fn action_cb(
    _app: sys::ghostty_app_t,
    target: sys::ghostty_target_s,
    action: sys::ghostty_action_s,
) -> bool {
    guard("action", false, || {
        let target = match target.tag {
            sys::GHOSTTY_TARGET_APP => Target::App,
            // SAFETY: the tag says the surface member is the active union field.
            sys::GHOSTTY_TARGET_SURFACE => {
                Target::Surface(tab_of_surface(unsafe { target.target.surface }))
            }
            _ => return false,
        };
        // SAFETY: `action.tag` selects the matching union member below.
        let parsed = unsafe { parse_action(&action) };
        crate::controller::dispatch_action(target, parsed)
    })
}

/// # Safety
/// `a` must be a well-formed action as delivered by libghostty (union member matches the tag).
unsafe fn parse_action(a: &sys::ghostty_action_s) -> Action {
    // SAFETY: forwarded contract; every parser only reads the union member selected by the tag.
    let parsed = unsafe {
        parse_tab_action(a)
            .or_else(|| parse_pointer_action(a))
            .or_else(|| parse_status_action(a))
            .or_else(|| parse_search_action(a))
            .or_else(|| parse_app_action(a))
    };
    parsed.unwrap_or(Action::Ignored(a.tag))
}

fn parse_goto_tab(value: i32) -> Option<GotoTab> {
    match value {
        -1 => Some(GotoTab::Previous),
        -2 => Some(GotoTab::Next),
        -3 => Some(GotoTab::Last),
        n if n > 0 => Some(GotoTab::Index(n as usize)),
        _ => None,
    }
}

fn parse_close_mode(mode: sys::ghostty_action_close_tab_mode_e) -> CloseTabMode {
    match mode {
        sys::GHOSTTY_ACTION_CLOSE_TAB_MODE_OTHER => CloseTabMode::Other,
        sys::GHOSTTY_ACTION_CLOSE_TAB_MODE_RIGHT => CloseTabMode::Right,
        _ => CloseTabMode::This,
    }
}

/// # Safety
/// `ptr` must be null or point to `len` readable bytes.
unsafe fn lossy_bytes(ptr: *const c_char, len: usize) -> Option<String> {
    if ptr.is_null() || len == 0 {
        return None;
    }
    // SAFETY: per the function contract.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// # Safety
/// Union reads must match `a.tag`.
unsafe fn parse_tab_action(a: &sys::ghostty_action_s) -> Option<Action> {
    let u = &a.action;
    // SAFETY: each read matches the tag in the arm.
    unsafe {
        match a.tag {
            sys::GHOSTTY_ACTION_QUIT => Some(Action::Quit),
            sys::GHOSTTY_ACTION_NEW_TAB => Some(Action::NewTab),
            sys::GHOSTTY_ACTION_CLOSE_TAB => {
                Some(Action::CloseTab(parse_close_mode(u.close_tab_mode)))
            }
            sys::GHOSTTY_ACTION_GOTO_TAB => parse_goto_tab(u.goto_tab).map(Action::GotoTab),
            sys::GHOSTTY_ACTION_MOVE_TAB => Some(Action::MoveTab(u.move_tab.amount)),
            sys::GHOSTTY_ACTION_SET_TITLE => Some(Action::SetTitle(cstr(u.set_title.title))),
            sys::GHOSTTY_ACTION_SET_TAB_TITLE => {
                Some(Action::SetTabTitle(cstr(u.set_tab_title.title)))
            }
            sys::GHOSTTY_ACTION_PWD => Some(Action::Pwd(cstr(u.pwd.pwd))),
            _ => None,
        }
    }
}

/// # Safety
/// Union reads must match `a.tag`.
unsafe fn parse_pointer_action(a: &sys::ghostty_action_s) -> Option<Action> {
    let u = &a.action;
    // SAFETY: each read matches the tag in the arm; URL buffers are valid for the call.
    unsafe {
        match a.tag {
            sys::GHOSTTY_ACTION_MOUSE_SHAPE => Some(Action::MouseShape(u.mouse_shape)),
            sys::GHOSTTY_ACTION_MOUSE_VISIBILITY => Some(Action::MouseVisible(
                u.mouse_visibility == sys::GHOSTTY_MOUSE_VISIBLE,
            )),
            sys::GHOSTTY_ACTION_MOUSE_OVER_LINK => Some(Action::MouseOverLink(lossy_bytes(
                u.mouse_over_link.url,
                u.mouse_over_link.len,
            ))),
            sys::GHOSTTY_ACTION_OPEN_URL => {
                lossy_bytes(u.open_url.url, u.open_url.len).map(Action::OpenUrl)
            }
            _ => None,
        }
    }
}

/// # Safety
/// Union reads must match `a.tag`.
unsafe fn parse_status_action(a: &sys::ghostty_action_s) -> Option<Action> {
    let u = &a.action;
    // SAFETY: each read matches the tag in the arm; strings are valid for the call.
    unsafe {
        match a.tag {
            sys::GHOSTTY_ACTION_RING_BELL => Some(Action::RingBell),
            sys::GHOSTTY_ACTION_SHOW_CHILD_EXITED => Some(Action::ShowChildExited {
                code: u.child_exited.exit_code,
            }),
            sys::GHOSTTY_ACTION_DESKTOP_NOTIFICATION => Some(Action::DesktopNotification {
                title: cstr(u.desktop_notification.title),
                body: cstr(u.desktop_notification.body),
            }),
            sys::GHOSTTY_ACTION_PROGRESS_REPORT => Some(Action::ProgressReport {
                state: u.progress_report.state,
            }),
            sys::GHOSTTY_ACTION_COMMAND_FINISHED => Some(Action::CommandFinished),
            sys::GHOSTTY_ACTION_SHELL_READY => Some(Action::ShellReady),
            _ => None,
        }
    }
}

/// # Safety
/// Union reads must match `a.tag`.
unsafe fn parse_search_action(a: &sys::ghostty_action_s) -> Option<Action> {
    let u = &a.action;
    // SAFETY: each read matches the tag in the arm; the needle is a C string valid for the call.
    unsafe {
        match a.tag {
            sys::GHOSTTY_ACTION_START_SEARCH => {
                Some(Action::StartSearch(cstr(u.start_search.needle)))
            }
            sys::GHOSTTY_ACTION_END_SEARCH => Some(Action::EndSearch),
            sys::GHOSTTY_ACTION_SEARCH_TOTAL => {
                Some(Action::SearchTotal(u.search_total.total as i64))
            }
            sys::GHOSTTY_ACTION_SEARCH_SELECTED => {
                Some(Action::SearchSelected(u.search_selected.selected as i64))
            }
            _ => None,
        }
    }
}

/// # Safety
/// Union reads must match `a.tag`.
unsafe fn parse_app_action(a: &sys::ghostty_action_s) -> Option<Action> {
    let u = &a.action;
    // SAFETY: each read matches the tag in the arm.
    unsafe {
        match a.tag {
            sys::GHOSTTY_ACTION_RENDER => Some(Action::Render),
            sys::GHOSTTY_ACTION_CELL_SIZE => Some(Action::CellSize),
            sys::GHOSTTY_ACTION_CONFIG_CHANGE => {
                Some(Action::ConfigChange(u.config_change.config as usize))
            }
            sys::GHOSTTY_ACTION_RELOAD_CONFIG => Some(Action::ReloadConfig {
                soft: u.reload_config.soft,
            }),
            sys::GHOSTTY_ACTION_OPEN_CONFIG => Some(Action::OpenConfig),
            sys::GHOSTTY_ACTION_SECURE_INPUT => Some(Action::SecureInput(match u.secure_input {
                sys::GHOSTTY_SECURE_INPUT_ON => Some(true),
                sys::GHOSTTY_SECURE_INPUT_OFF => Some(false),
                _ => None,
            })),
            sys::GHOSTTY_ACTION_RENDERER_HEALTH => Some(Action::RendererHealth {
                healthy: u.renderer_health == sys::GHOSTTY_RENDERER_HEALTH_HEALTHY,
            }),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Clipboard / close callbacks. Their userdata is the *surface* userdata (TabId box).
// ---------------------------------------------------------------------------

pub(super) unsafe extern "C" fn read_clipboard_cb(
    ud: *mut c_void,
    location: sys::ghostty_clipboard_e,
    state: *mut c_void,
    request: sys::ghostty_clipboard_request_e,
    mimes: *const *const c_char,
    mimes_len: usize,
    list: bool,
) -> sys::ghostty_clipboard_read_result_e {
    guard(
        "read_clipboard",
        sys::GHOSTTY_CLIPBOARD_READ_UNSUPPORTED,
        || {
            // SAFETY: `ud` is this surface's userdata.
            let Some(tab) = (unsafe { tab_from_userdata(ud) }) else {
                return sys::GHOSTTY_CLIPBOARD_READ_UNSUPPORTED;
            };
            if location != sys::GHOSTTY_CLIPBOARD_STANDARD {
                return sys::GHOSTTY_CLIPBOARD_READ_UNSUPPORTED;
            }
            // Only the requested representations are read. A LIST request asks for none (its
            // MIME list is empty), so the pasteboard text is never read for it (SPEC §4.4).
            // SAFETY: `mimes` holds `mimes_len` NUL-terminated strings.
            let wants_text = unsafe { offers_text(mimes, mimes_len) };
            let Some(surface) = crate::controller::surface_for(tab) else {
                return sys::GHOSTTY_CLIPBOARD_READ_UNSUPPORTED;
            };
            let text = if wants_text {
                crate::clipboard::read_text(request == sys::GHOSTTY_CLIPBOARD_REQUEST_PASTE)
            } else {
                None
            };
            match read_answer(wants_text, list, text) {
                ReadAnswer::Unavailable => return sys::GHOSTTY_CLIPBOARD_READ_UNAVAILABLE,
                ReadAnswer::Complete { text, list } => {
                    let available = if list {
                        crate::clipboard::pasteboard_types()
                    } else {
                        Vec::new()
                    };
                    complete_text_request(surface, text.as_deref(), &available, state, false);
                }
            }
            sys::GHOSTTY_CLIPBOARD_READ_STARTED
        },
    )
}

/// How a clipboard read request is answered.
#[derive(Debug, PartialEq, Eq)]
enum ReadAnswer {
    /// A representation was requested and the pasteboard has none of it.
    Unavailable,
    /// Complete the request with `text` (none for a listing) and, with `list`, the MIME listing.
    Complete { text: Option<String>, list: bool },
}

/// Decide the answer of a read request: a requested representation that is missing makes the
/// request unavailable, while a LIST request is completed with the listing alone.
fn read_answer(wants_text: bool, list: bool, text: Option<String>) -> ReadAnswer {
    if wants_text && text.is_none() {
        return ReadAnswer::Unavailable;
    }
    ReadAnswer::Complete { text, list }
}

/// Whether the requested MIME list includes `text/plain`.
///
/// # Safety
/// `mimes` must point to `len` valid NUL-terminated strings.
unsafe fn offers_text(mimes: *const *const c_char, len: usize) -> bool {
    (0..len).any(|i| {
        // SAFETY: per the function contract.
        let mime = unsafe { cstr(*mimes.add(i)) };
        mime == "text/plain"
    })
}

/// Complete a clipboard request: the `text/plain` representation `text` (none for a listing)
/// plus the MIME types `available` when a listing was asked for. `confirmed` is whether the
/// user already allowed it; `false` lets libghostty decide whether to ask.
fn complete_text_request(
    surface: super::SurfaceHandle,
    text: Option<&str>,
    available: &[String],
    state: *mut c_void,
    confirmed: bool,
) {
    let mime = c"text/plain";
    let content = text.map(|t| sys::ghostty_clipboard_content_s {
        mime: mime.as_ptr(),
        data: t.as_ptr() as *const c_char,
        len: t.len(),
    });
    let contents = content.as_ref().map_or(std::ptr::null(), |c| c as *const _);
    let names: Vec<CString> = available
        .iter()
        .filter_map(|t| CString::new(t.clone()).ok())
        .collect();
    let listed: Vec<*const c_char> = names.iter().map(|name| name.as_ptr()).collect();
    let complete = sys::ghostty_clipboard_complete_s {
        contents,
        contents_len: usize::from(content.is_some()),
        available: listed.as_ptr(),
        available_len: listed.len(),
        confirmed,
        remember: false,
    };
    // SAFETY: all pointers in `complete` outlive the call; libghostty copies the data.
    unsafe { sys::ghostty_surface_complete_clipboard_request(surface.0, &complete, state) };
}

/// Deny request `state` through the live `surface`; libghostty then frees the request state.
fn deny_request(surface: super::SurfaceHandle, state: usize) {
    // SAFETY: `surface` is live and `state` is the opaque token libghostty gave this request;
    // the call consumes the token, so it is not used again.
    unsafe { sys::ghostty_surface_deny_clipboard_request(surface.0, state as *mut c_void) };
}

/// Deny request `state` of `tab` right away through its live surface.
fn deny_now(tab: TabId, state: usize) {
    if let Some(surface) = crate::controller::surface_for(tab) {
        deny_request(surface, state);
    }
}

/// Completes (or denies) the pending request `state` of `tab` once the user answered. The
/// request is answered through the tab's live surface. Once the tab is gone its surface has
/// been freed and libghostty owns the request state, so nothing is touched: a closing surface
/// denies its pending request in [`close_surface_cb`] instead, while the handle is valid.
pub fn finish_confirmed_request(tab: TabId, state: usize, text: Option<&str>, listed: &[String]) {
    let Some(surface) = crate::controller::surface_for(tab) else {
        return;
    };
    match text {
        Some(t) => complete_text_request(surface, Some(t), listed, state as *mut c_void, true),
        None => deny_request(surface, state),
    }
}

/// The confirmation a clipboard request kind needs, or `None` when it is denied without a
/// prompt. Every kind libghostty defines is listed: a LIST request only lists types and never
/// asks consent, and so does any unknown value.
fn confirm_kind(
    request: sys::ghostty_clipboard_request_e,
) -> Option<crate::clipboard::ConfirmKind> {
    use crate::clipboard::ConfirmKind;
    match request {
        sys::GHOSTTY_CLIPBOARD_REQUEST_PASTE => Some(ConfirmKind::UnsafePaste),
        sys::GHOSTTY_CLIPBOARD_REQUEST_OSC_52_READ => Some(ConfirmKind::Osc52Read),
        sys::GHOSTTY_CLIPBOARD_REQUEST_OSC_52_WRITE => Some(ConfirmKind::Osc52Write),
        sys::GHOSTTY_CLIPBOARD_REQUEST_KITTY_READ => Some(ConfirmKind::KittyRead),
        sys::GHOSTTY_CLIPBOARD_REQUEST_KITTY_WRITE => Some(ConfirmKind::KittyWrite),
        sys::GHOSTTY_CLIPBOARD_REQUEST_LIST => None,
        _ => None,
    }
}

pub(super) unsafe extern "C" fn confirm_read_clipboard_cb(
    ud: *mut c_void,
    confirm: *const sys::ghostty_clipboard_confirm_s,
    state: *mut c_void,
    request: sys::ghostty_clipboard_request_e,
) {
    guard("confirm_read_clipboard", (), || {
        // SAFETY: `ud` is this surface's userdata.
        let Some(tab) = (unsafe { tab_from_userdata(ud) }) else {
            return;
        };
        let state = state as usize;
        let Some(kind) = confirm_kind(request) else {
            deny_now(tab, state);
            return;
        };
        // One confirmation at a time (SPEC §4.4): while another is pending, this request is
        // denied rather than stacking a second prompt.
        if !crate::clipboard::enter_read(tab, state) {
            deny_now(tab, state);
            return;
        }
        // Copy out what the completion asked for now; the borrowed pointers die after return.
        // SAFETY: `confirm` is null or valid for this call, with readable `contents` and
        // `available` arrays of `contents_len` / `available_len` NUL-terminated entries.
        let (text, listed) = unsafe {
            let c = confirm.as_ref();
            (
                c.and_then(|c| first_text(c.contents, c.contents_len)),
                c.map(|c| listed_types(c.available, c.available_len))
                    .unwrap_or_default(),
            )
        };
        // Never block inside the callback: show the alert from the main queue after this
        // stack unwinds, then complete the request with the answer. The state machine
        // keeps the slot occupied while the alert is up (SPEC §4.4), so a nested request
        // is denied by `enter_read` and a close can still deny this one.
        dispatch2::DispatchQueue::main().exec_async(move || {
            crate::clipboard::resolve_pending_read(
                tab,
                kind,
                text,
                crate::clipboard::confirm,
                |pending, answer| {
                    finish_confirmed_request(
                        pending.tab,
                        pending.state,
                        answer.as_deref(),
                        &listed,
                    );
                },
            );
        });
    })
}

/// The MIME types of a listing, copied out (the borrow ends with the call).
///
/// # Safety
/// `available` must hold `len` NUL-terminated strings (null is fine when `len` is 0).
unsafe fn listed_types(available: *const *const c_char, len: usize) -> Vec<String> {
    // SAFETY: per the function contract; each string is readable for the call.
    (0..len)
        .map(|i| unsafe { cstr(*available.add(i)) })
        .collect()
}

/// The data of one `text/plain` representation, copied out (the borrow ends with the call).
fn text_of(entry: &sys::ghostty_clipboard_content_s) -> Option<String> {
    // SAFETY: `mime` is null or a NUL-terminated string valid for the call.
    if unsafe { cstr(entry.mime) } != "text/plain" || entry.data.is_null() {
        return None;
    }
    // SAFETY: `data` holds `len` readable bytes for the duration of the caller.
    let bytes = unsafe { std::slice::from_raw_parts(entry.data as *const u8, entry.len) };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// The first `text/plain` representation among `len` entries, if any.
///
/// # Safety
/// `entries` must hold `len` readable entries (null is fine when `len` is 0).
unsafe fn first_text(
    entries: *const sys::ghostty_clipboard_content_s,
    len: usize,
) -> Option<String> {
    // SAFETY: per the function contract; each entry is readable for the call.
    (0..len)
        .map(|i| unsafe { &*entries.add(i) })
        .find_map(text_of)
}

pub(super) unsafe extern "C" fn write_clipboard_cb(
    _ud: *mut c_void,
    location: sys::ghostty_clipboard_e,
    contents: *const sys::ghostty_clipboard_content_s,
    len: usize,
    confirm: bool,
) -> bool {
    guard("write_clipboard", false, || {
        if location != sys::GHOSTTY_CLIPBOARD_STANDARD || contents.is_null() || len == 0 {
            return false;
        }
        // SAFETY: `contents` holds `len` entries valid for this call.
        let Some(text) = (unsafe { first_text(contents, len) }) else {
            return false;
        };
        if !confirm {
            return crate::clipboard::write_text(&text);
        }
        // OSC 52 write needing confirmation (SPEC §4.4). Never block inside the callback:
        // the prompt is shown from a deferred main-queue block and the pasteboard is written
        // only after the user allows it. While another confirmation is pending, the write is
        // denied outright.
        if !crate::clipboard::enter_write() {
            return false;
        }
        dispatch2::DispatchQueue::main().exec_async(move || {
            if crate::clipboard::confirm(crate::clipboard::ConfirmKind::Osc52Write, &text) {
                crate::clipboard::write_text(&text);
            }
            crate::clipboard::leave_write();
        });
        // Returns `false`: nothing has been written at this point, and nothing may be reported
        // that did not happen. libghostty uses the value only to log `ClipboardWriteFailed`
        // (`setClipboard` in apprt/embedded.zig); OSC 52 has no reply to the program, so no
        // program-visible result depends on it.
        false
    })
}

pub(super) unsafe extern "C" fn close_surface_cb(ud: *mut c_void, process_alive: bool) {
    guard("close_surface", (), || {
        // SAFETY: `ud` is this surface's userdata.
        let Some(tab) = (unsafe { tab_from_userdata(ud) }) else {
            return;
        };
        // The surface is still live here, so its pending clipboard request is denied now:
        // once the deferred close frees it, the request state could no longer be answered.
        deny_pending_for(tab);
        // Never free the surface from inside its own callback.
        dispatch2::DispatchQueue::main().exec_async(move || {
            crate::controller::on_close_surface(tab, process_alive);
        });
    })
}

/// Deny the clipboard request of `tab` that is waiting for the user, through the surface
/// that is still live. The deferred prompt then finds nothing to answer.
pub fn deny_pending_for(tab: TabId) {
    let Some(pending) = crate::clipboard::take_read(tab) else {
        return;
    };
    if let Some(surface) = crate::controller::surface_for(tab) {
        deny_request(surface, pending.state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zeroed action carrying `tag` and whatever `fill` sets, shaped exactly like the
    /// struct libghostty hands to `action_cb`.
    fn action(
        tag: sys::ghostty_action_tag_e,
        fill: impl FnOnce(&mut sys::ghostty_action_u),
    ) -> sys::ghostty_action_s {
        let mut a = sys::ghostty_action_s {
            tag,
            ..Default::default()
        };
        fill(&mut a.action);
        a
    }

    /// Parse one action; the union member always matches the tag (the parser contract).
    fn parsed(
        tag: sys::ghostty_action_tag_e,
        fill: impl FnOnce(&mut sys::ghostty_action_u),
    ) -> Action {
        // SAFETY: `action` sets the union member the tag selects.
        unsafe { parse_action(&action(tag, fill)) }
    }

    #[test]
    fn goto_tab_values_map_to_the_destinations() {
        let goto = |value| parsed(sys::GHOSTTY_ACTION_GOTO_TAB, |u| u.goto_tab = value);
        assert!(matches!(goto(-1), Action::GotoTab(GotoTab::Previous)));
        assert!(matches!(goto(-2), Action::GotoTab(GotoTab::Next)));
        assert!(matches!(goto(-3), Action::GotoTab(GotoTab::Last)));
        // a positive number is a 1-based tab index
        assert!(matches!(goto(4), Action::GotoTab(GotoTab::Index(4))));
    }

    #[test]
    fn goto_tab_zero_is_not_a_tab() {
        // nothing handles 0, so it is ignored with its tag
        let tag = sys::GHOSTTY_ACTION_GOTO_TAB;
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_GOTO_TAB, |u| u.goto_tab = 0),
            Action::Ignored(t) if t == tag
        ));
    }

    #[test]
    fn close_tab_modes() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_CLOSE_TAB, |u| u.close_tab_mode =
                sys::GHOSTTY_ACTION_CLOSE_TAB_MODE_OTHER),
            Action::CloseTab(CloseTabMode::Other)
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_CLOSE_TAB, |u| u.close_tab_mode =
                sys::GHOSTTY_ACTION_CLOSE_TAB_MODE_RIGHT),
            Action::CloseTab(CloseTabMode::Right)
        ));
        // anything else (including the zero value) closes this tab
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_CLOSE_TAB, |_| {}),
            Action::CloseTab(CloseTabMode::This)
        ));
    }

    #[test]
    fn move_tab_carries_its_offset() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_MOVE_TAB, |u| u.move_tab.amount = -2),
            Action::MoveTab(-2)
        ));
    }

    #[test]
    fn titles_and_pwd_are_copied() {
        let title = CString::new("new title").unwrap();
        let tab_title = CString::new("tab title").unwrap();
        let pwd = CString::new("/tmp/dir").unwrap();
        let (title_ptr, tab_title_ptr, pwd_ptr) =
            (title.as_ptr(), tab_title.as_ptr(), pwd.as_ptr());
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SET_TITLE, |u| u.set_title.title = title_ptr),
            Action::SetTitle(ref s) if s == "new title"
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SET_TAB_TITLE, |u| u.set_tab_title.title = tab_title_ptr),
            Action::SetTabTitle(ref s) if s == "tab title"
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_PWD, |u| u.pwd.pwd = pwd_ptr),
            Action::Pwd(ref s) if s == "/tmp/dir"
        ));
    }

    #[test]
    fn a_null_title_is_an_empty_string() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SET_TITLE, |_| {}),
            Action::SetTitle(ref s) if s.is_empty()
        ));
    }

    #[test]
    fn a_search_needle_is_copied() {
        let needle = CString::new("find me").unwrap();
        let needle_ptr = needle.as_ptr();
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_START_SEARCH, |u| u.start_search.needle = needle_ptr),
            Action::StartSearch(ref s) if s == "find me"
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_END_SEARCH, |_| {}),
            Action::EndSearch
        ));
    }

    #[test]
    fn search_counts_are_signed() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SEARCH_TOTAL, |u| u.search_total.total =
                7),
            Action::SearchTotal(7)
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SEARCH_SELECTED, |u| u
                .search_selected
                .selected = 2),
            Action::SearchSelected(2)
        ));
    }

    #[test]
    fn an_open_url_is_lossy() {
        // not valid UTF-8: replaced, not a panic
        let bytes = [0x66u8, 0x6f, 0x6f, 0xff];
        let url: *const c_char = bytes.as_ptr().cast();
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_OPEN_URL, |u| {
                u.open_url.url = url;
                u.open_url.len = bytes.len();
            }),
            Action::OpenUrl(ref s) if s == "foo\u{fffd}"
        ));
    }

    #[test]
    fn an_empty_url_is_ignored() {
        let tag = sys::GHOSTTY_ACTION_OPEN_URL;
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_OPEN_URL, |_| {}),
            Action::Ignored(t) if t == tag
        ));
    }

    #[test]
    fn a_missing_link_is_no_link() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_MOUSE_OVER_LINK, |_| {}),
            Action::MouseOverLink(None)
        ));
    }

    #[test]
    fn mouse_actions() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_MOUSE_SHAPE, |u| u.mouse_shape =
                sys::GHOSTTY_MOUSE_SHAPE_POINTER),
            Action::MouseShape(sys::GHOSTTY_MOUSE_SHAPE_POINTER)
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_MOUSE_VISIBILITY, |u| u
                .mouse_visibility =
                sys::GHOSTTY_MOUSE_VISIBLE),
            Action::MouseVisible(true)
        ));
    }

    #[test]
    fn bell_and_exit_code() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_RING_BELL, |_| {}),
            Action::RingBell
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SHOW_CHILD_EXITED, |u| u
                .child_exited
                .exit_code =
                3),
            Action::ShowChildExited { code: 3 }
        ));
    }

    #[test]
    fn a_desktop_notification_carries_title_and_body() {
        let title = CString::new("Title").unwrap();
        let body = CString::new("Body").unwrap();
        let (title_ptr, body_ptr) = (title.as_ptr(), body.as_ptr());
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_DESKTOP_NOTIFICATION, |u| {
                u.desktop_notification.title = title_ptr;
                u.desktop_notification.body = body_ptr;
            }),
            Action::DesktopNotification { ref title, ref body } if title == "Title" && body == "Body"
        ));
    }

    #[test]
    fn progress_and_command_signals() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_PROGRESS_REPORT, |u| u
                .progress_report
                .state = 2),
            Action::ProgressReport { state: 2 }
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_COMMAND_FINISHED, |_| {}),
            Action::CommandFinished
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SHELL_READY, |_| {}),
            Action::ShellReady
        ));
    }

    #[test]
    fn simple_app_actions() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_RENDER, |_| {}),
            Action::Render
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_CELL_SIZE, |_| {}),
            Action::CellSize
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_OPEN_CONFIG, |_| {}),
            Action::OpenConfig
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_RELOAD_CONFIG, |u| u
                .reload_config
                .soft = true),
            Action::ReloadConfig { soft: true }
        ));
    }

    #[test]
    fn secure_input_modes() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SECURE_INPUT, |u| u.secure_input =
                sys::GHOSTTY_SECURE_INPUT_ON),
            Action::SecureInput(Some(true))
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SECURE_INPUT, |u| u.secure_input =
                sys::GHOSTTY_SECURE_INPUT_OFF),
            Action::SecureInput(Some(false))
        ));
        // the toggle value has no argument to carry
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_SECURE_INPUT, |u| u.secure_input =
                sys::GHOSTTY_SECURE_INPUT_TOGGLE),
            Action::SecureInput(None)
        ));
    }

    #[test]
    fn renderer_health_is_typed() {
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_RENDERER_HEALTH, |u| u.renderer_health =
                sys::GHOSTTY_RENDERER_HEALTH_HEALTHY),
            Action::RendererHealth { healthy: true }
        ));
        assert!(matches!(
            parsed(sys::GHOSTTY_ACTION_RENDERER_HEALTH, |u| u.renderer_health =
                sys::GHOSTTY_RENDERER_HEALTH_UNHEALTHY),
            Action::RendererHealth { healthy: false }
        ));
    }

    #[test]
    fn an_unknown_tag_is_ignored_with_its_number() {
        // the tag must travel so the log line can name it
        assert!(matches!(parsed(999, |_| {}), Action::Ignored(999)));
    }

    #[test]
    fn every_clipboard_request_kind_has_its_own_wording() {
        let kind = |r: sys::ghostty_clipboard_request_e| confirm_kind(r);
        use crate::clipboard::ConfirmKind;
        assert_eq!(
            kind(sys::GHOSTTY_CLIPBOARD_REQUEST_PASTE),
            Some(ConfirmKind::UnsafePaste)
        );
        assert_eq!(
            kind(sys::GHOSTTY_CLIPBOARD_REQUEST_OSC_52_READ),
            Some(ConfirmKind::Osc52Read)
        );
        assert_eq!(
            kind(sys::GHOSTTY_CLIPBOARD_REQUEST_OSC_52_WRITE),
            Some(ConfirmKind::Osc52Write)
        );
        assert_eq!(
            kind(sys::GHOSTTY_CLIPBOARD_REQUEST_KITTY_READ),
            Some(ConfirmKind::KittyRead)
        );
        assert_eq!(
            kind(sys::GHOSTTY_CLIPBOARD_REQUEST_KITTY_WRITE),
            Some(ConfirmKind::KittyWrite)
        );
        // a Kitty read is not presented as a clipboard write
        assert_ne!(
            kind(sys::GHOSTTY_CLIPBOARD_REQUEST_KITTY_READ),
            kind(sys::GHOSTTY_CLIPBOARD_REQUEST_OSC_52_WRITE)
        );
    }

    #[test]
    fn a_list_request_needs_no_consent_and_reads_no_text() {
        assert_eq!(confirm_kind(sys::GHOSTTY_CLIPBOARD_REQUEST_LIST), None);
        // a value libghostty does not define is denied too, never prompted
        assert_eq!(confirm_kind(99), None);
        // the MIME list of a LIST request is empty, so nothing is read from the pasteboard
        assert!(!unsafe { offers_text(std::ptr::null(), 0) });
        let plain = CString::new("text/plain").unwrap();
        let mimes = [plain.as_ptr()];
        assert!(unsafe { offers_text(mimes.as_ptr(), 1) });
    }

    #[test]
    fn a_list_request_is_completed_with_the_listing_alone() {
        // nothing requested, nothing read: still answered, with the MIME listing
        assert_eq!(
            read_answer(false, true, None),
            ReadAnswer::Complete {
                text: None,
                list: true
            }
        );
        // a requested representation that is missing makes the request unavailable
        assert_eq!(read_answer(true, false, None), ReadAnswer::Unavailable);
        let text = Some("abc".to_string());
        assert_eq!(
            read_answer(true, true, text.clone()),
            ReadAnswer::Complete { text, list: true }
        );
    }
}
