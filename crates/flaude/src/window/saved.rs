//! Window state that outlives a run (SPEC §8.1) and the config notice pill (SPEC §4.3.2b).

use super::{MainWindow, rect};
use crate::persist::WindowState;
use crate::theme;
use objc2_app_kit::{NSLineBreakMode, NSScreen};
use objc2_foundation::{MainThreadMarker, NSIntersectsRect, NSRect};

/// A saved frame is only used if enough of it lands on a connected screen.
const MIN_VISIBLE: f64 = 100.0;

fn frame_is_visible(frame: NSRect, mtm: MainThreadMarker) -> bool {
    NSScreen::screens(mtm).iter().any(|screen| {
        let visible = screen.visibleFrame();
        let overlaps = NSIntersectsRect(frame, visible);
        let overlap_width = frame.origin.x.max(visible.origin.x);
        let right = (frame.origin.x + frame.size.width).min(visible.origin.x + visible.size.width);
        overlaps && right - overlap_width >= MIN_VISIBLE
    })
}

impl MainWindow {
    /// The window frame and sidebar layout as they are right now.
    pub fn saved_state(&self) -> WindowState {
        let frame = self.window.frame();
        let collapsed = self.sidebar_collapsed();
        let width = if collapsed {
            self.saved_sidebar_width.get()
        } else {
            self.sidebar.view.frame().size.width
        };
        WindowState {
            frame: Some([
                frame.origin.x,
                frame.origin.y,
                frame.size.width,
                frame.size.height,
            ]),
            sidebar_width: width,
            sidebar_collapsed: collapsed,
            config_width: None,
        }
    }

    /// Apply a `sidebar.width` setting change while the app runs (SPEC §3.3.1): move the
    /// divider now, or remember the width for the next expand when the sidebar is hidden.
    pub fn set_sidebar_width(&self, width: f64) {
        let width = width.clamp(theme::SIDEBAR_MIN_WIDTH, theme::SIDEBAR_MAX_WIDTH);
        self.saved_sidebar_width.set(width);
        if !self.sidebar_collapsed() {
            self.split.setPosition_ofDividerAtIndex(width, 0);
        }
    }

    /// Apply a saved frame (if it is still on screen) and sidebar layout, without animation.
    pub fn restore(&self, state: &WindowState, mtm: MainThreadMarker) {
        if let Some([x, y, width, height]) = state.frame {
            let frame = rect(x, y, width, height);
            if frame_is_visible(frame, mtm) && width >= 640.0 && height >= 400.0 {
                self.window.setFrame_display(frame, false);
            }
        }
        let width = state
            .sidebar_width
            .clamp(theme::SIDEBAR_MIN_WIDTH, theme::SIDEBAR_MAX_WIDTH);
        self.saved_sidebar_width.set(width);
        self.split.setPosition_ofDividerAtIndex(width, 0);
        if state.sidebar_collapsed {
            self.sidebar.view.setHidden(true);
            self.split.adjustSubviews();
        }
        self.layout_traffic_lights();
    }

    /// Show a non-blocking notice (config problems) at the top of the terminal column. A
    /// notice wider than the column is cut to fit, label included: it truncates instead of
    /// overflowing the pill.
    pub fn show_notice(&self, text: &str) {
        self.notice.set_text(text);
        self.notice
            .set_truncation(NSLineBreakMode::ByTruncatingTail);
        let size = self.notice.layout(Some(theme::current().status_attention));
        let column = self.terminals.bounds().size;
        let room = (column.width - 2.0 * theme::POPOVER_MARGIN).max(1.0);
        let width = self.notice.constrain_label_width(size, room);
        let x = ((column.width - width) / 2.0).round();
        let y = column.height - theme::POPOVER_MARGIN - size.height;
        self.notice.view.setFrame(rect(x, y, width, size.height));
        self.notice.view.setHidden(false);
    }

    pub fn hide_notice(&self) {
        self.notice.view.setHidden(true);
    }

    /// The notice pill's current text (`None` when hidden; read by the debug driver).
    #[cfg(debug_assertions)]
    pub fn notice_text(&self) -> Option<String> {
        if self.notice.view.isHidden() {
            None
        } else {
            Some(self.notice.text())
        }
    }
}
