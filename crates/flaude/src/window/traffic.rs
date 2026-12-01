//! Positioning of the standard window buttons on the sidebar's alignment axis (SPEC §3.7.4):
//! their left edge sits on `ALIGN_X` and they are centred in the 44 pt header zone.

use crate::theme;
use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSViewFrameDidChangeNotification, NSWindow, NSWindowButton, NSWindowStyleMask,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize,
};
use std::cell::Cell;
use std::ptr::NonNull;

/// Re-apply the traffic-light layout. AppKit resets it on resize, so callers run this from
/// the window delegate as well.
pub fn layout(window: &NSWindow) {
    if is_full_screen(window) {
        return;
    }
    // Moving a button posts a frame notification that would re-enter this function.
    if APPLYING.with(|flag| flag.replace(true)) {
        return;
    }
    apply_layout(window);
    APPLYING.with(|flag| flag.set(false));
    if !is_aligned(window) {
        settle(window.retain(), SETTLE_ATTEMPTS);
    }
}

/// AppKit sometimes moves a button back while we are still laying out (its own layout pass);
/// look again on the next turns of the run loop, a few times at most.
fn settle(window: Retained<NSWindow>, attempts_left: u8) {
    if attempts_left == 0 {
        return;
    }
    crate::controller::defer(move || {
        if is_aligned(&window) {
            return;
        }
        layout_once(&window);
        settle(window, attempts_left - 1);
    });
}

/// One layout pass without the follow-up check.
fn layout_once(window: &NSWindow) {
    if is_full_screen(window) {
        return;
    }
    if APPLYING.with(|flag| flag.replace(true)) {
        return;
    }
    apply_layout(window);
    APPLYING.with(|flag| flag.set(false));
}

/// Whether the window is in, entering or leaving full screen. AppKit owns the title bar then;
/// resizing its container from inside the transition sends AppKit into a recursive layout
/// loop (`_syncToolbarPosition` <-> `_updateTitlebarContainerViewFrameIfNecessary`) that
/// overflows the stack and kills the app.
fn is_full_screen(window: &NSWindow) -> bool {
    window.styleMask().contains(NSWindowStyleMask::FullScreen)
}

/// How many times `settle` retries before giving up.
const SETTLE_ATTEMPTS: u8 = 4;

thread_local! {
    static APPLYING: Cell<bool> = const { Cell::new(false) };
}

fn apply_layout(window: &NSWindow) {
    let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) else {
        return;
    };
    let Some(miniaturize) = window.standardWindowButton(NSWindowButton::MiniaturizeButton) else {
        return;
    };
    let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) else {
        return;
    };
    resize_titlebar(window, &close);
    for (index, button) in [close, miniaturize, zoom].iter().enumerate() {
        let (x, y) = button_origin(index, button.frame().size.height);
        button.setFrameOrigin(NSPoint::new(x, y));
    }
}

/// Make the title bar container exactly as tall as the header zone, pinned to the top.
fn resize_titlebar(window: &NSWindow, close: &objc2_app_kit::NSButton) {
    // SAFETY: plain view-hierarchy queries on the main thread.
    let (titlebar, container) = unsafe {
        let Some(titlebar) = close.superview() else {
            return;
        };
        let Some(container) = titlebar.superview() else {
            return;
        };
        (titlebar, container)
    };
    let _ = titlebar;
    let window_height = window.frame().size.height;
    let width = container.frame().size.width;
    let origin = NSPoint::new(0.0, window_height - theme::HEADER_HEIGHT);
    let wanted = NSRect::new(origin, NSSize::new(width, theme::HEADER_HEIGHT));
    // Setting an identical frame still makes AppKit re-lay out the buttons.
    if container.frame() != wanted {
        container.setFrame(wanted);
    }
}

/// Whether all three buttons already sit where `layout` puts them.
fn is_aligned(window: &NSWindow) -> bool {
    let kinds = [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ];
    kinds.iter().enumerate().all(|(index, kind)| {
        let Some(button) = window.standardWindowButton(*kind) else {
            return true;
        };
        let frame = button.frame();
        let (x, y) = button_origin(index, frame.size.height);
        (frame.origin.x - x).abs() < 0.5 && (frame.origin.y - y).abs() < 0.5
    })
}

/// Where button number `index` (close, minimise, zoom) belongs.
fn button_origin(index: usize, height: f64) -> (f64, f64) {
    let x = theme::ALIGN_X + index as f64 * theme::TRAFFIC_LIGHT_SPACING;
    (x, (theme::HEADER_HEIGHT - height) / 2.0)
}

/// Keep the buttons on the axis: AppKit moves them back whenever it re-lays out the title bar
/// (appearance or opacity changes, resizes, key changes), so watch their frames and re-apply.
/// Returns the observer tokens, which must be kept alive.
pub fn keep_aligned(
    window: &Retained<NSWindow>,
) -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let kinds = [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ];
    let center = NSNotificationCenter::defaultCenter();
    let mut tokens = Vec::new();
    for kind in kinds {
        let Some(button) = window.standardWindowButton(kind) else {
            continue;
        };
        button.setPostsFrameChangedNotifications(true);
        let watched = window.clone();
        let handler = block2::RcBlock::new(move |_notification: NonNull<NSNotification>| {
            if is_aligned(&watched) {
                return;
            }
            // Never lay out from inside AppKit's own title bar pass: that re-enters it.
            let window = watched.clone();
            crate::controller::defer(move || layout(&window));
        });
        // SAFETY: the block only touches the window it retains.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSViewFrameDidChangeNotification),
                Some(&button),
                None,
                &handler,
            )
        };
        tokens.push(token);
    }
    tokens
}
