//! The terminal header title (SPEC §3.2.5): the active tab's display title, centred in the
//! 44 pt header row above the terminal pane.
//!
//! One small label; updates only on title/active-tab change events (`refresh_chrome`),
//! deduplicated so identical text never touches the field. The field sits under the
//! window's own titlebar container, so the whole band keeps its drag behaviour and clicks
//! are ignored (double click keeps the system titlebar zoom).

use crate::theme::{self, Rgba};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSUserInterfaceItemIdentification;
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSAutoresizingMaskOptions, NSLineBreakMode, NSTextAlignment,
    NSTextField, NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::CALayer;
use std::cell::RefCell;

/// Accessibility identifier (the input driver's `expect-header-title`).
pub const IDENTIFIER: &str = "main.header-title";

/// Horizontal breathing room on both sides while the terminal pane starts right of the
/// sidebar.
const INSET_PANE: f64 = 24.0;

/// Horizontal inset while the sidebar is collapsed, so the centred title stays clear of
/// the traffic lights that then sit over the terminal pane (SPEC §3.2.5).
const INSET_COLLAPSED: f64 =
    theme::ALIGN_X + 2.0 * theme::TRAFFIC_LIGHT_SPACING + theme::ICON_HIT + 12.0;

/// Height of the one-line field; centred vertically in [`theme::HEADER_HEIGHT`].
const FIELD_HEIGHT: f64 = 16.0;

pub struct HeaderTitle {
    field: Retained<NSTextField>,
    /// The active tab's hue dot, just before the title (SPEC §3.16.3c).
    dot: Retained<CALayer>,
    /// The hue currently shown; `None` while the tab has no colour to show.
    hue: RefCell<Option<Rgba>>,
    /// The text currently shown; `None` while hidden (deduplication, SPEC §3.2.5).
    shown: RefCell<Option<String>>,
}

impl HeaderTitle {
    pub fn new(mtm: MainThreadMarker) -> HeaderTitle {
        let field = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        field.setEditable(false);
        field.setSelectable(false);
        field.setBezeled(false);
        field.setDrawsBackground(false);
        field.setIdentifier(Some(&NSString::from_str(IDENTIFIER)));
        // Middle truncation with the tokens of §3.7 (SPEC §3.2.5).
        field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        field.setAlignment(NSTextAlignment::Center);
        field.setHidden(true);
        field.setWantsLayer(true);
        let dot = CALayer::new();
        dot.setCornerRadius(theme::TAB_DOT / 2.0);
        dot.setBackgroundColor(Some(&Rgba::CLEAR.cg()));
        dot.setHidden(true);
        if let Some(layer) = field.layer() {
            layer.addSublayer(&dot);
        }
        HeaderTitle {
            field,
            dot,
            hue: RefCell::new(None),
            shown: RefCell::new(None),
        }
    }

    /// The field as a view, for adding to the terminal column.
    pub fn view(&self) -> &NSView {
        &self.field
    }

    /// Show `title` (or hide it when empty) with the tab's `hue` dot before it, skipping
    /// identical text. The caller invokes this on title, colour and active-tab change
    /// events only (SPEC §3.2.5, §3.16.3c).
    pub fn set_text(&self, title: Option<&str>, hue: Option<theme::Rgba>) {
        let wanted = title.filter(|text| !text.trim().is_empty());
        let hue_changed = *self.hue.borrow() != hue;
        *self.hue.borrow_mut() = hue;
        let previous = self.shown.replace(wanted.map(str::to_string));
        if previous.as_deref() == wanted && !hue_changed {
            return;
        }
        match wanted {
            Some(text) => {
                self.field.setStringValue(&NSString::from_str(text));
                self.field.setHidden(false);
            }
            None => self.field.setHidden(true),
        }
        self.place_dot();
    }

    /// Put the hue dot just left of the centred title, or hide it when the title is so long
    /// that it truncates (SPEC §3.16.3c).
    fn place_dot(&self) {
        let shown = *self.hue.borrow();
        let Some(hue) = shown.filter(|_| theme::layout().tab_colors) else {
            self.dot.setHidden(true);
            return;
        };
        let bounds = self.field.bounds();
        let text_width = self.field.attributedStringValue().size().width;
        let free = bounds.size.width - text_width;
        let room = theme::TAB_DOT + theme::TAB_DOT_GAP;
        if free < 2.0 * room {
            self.dot.setHidden(true);
            return;
        }
        let x = (free / 2.0 - room).max(0.0);
        let y = (bounds.size.height - theme::TAB_DOT) / 2.0;
        self.dot.setFrame(NSRect::new(
            NSPoint::new(x, y),
            NSSize::new(theme::TAB_DOT, theme::TAB_DOT),
        ));
        self.dot.setBackgroundColor(Some(&hue.cg()));
        self.dot.setHidden(false);
    }

    /// The hue dot as the driver sees it: hidden, or shown with this colour (which must be
    /// the active tab's hue in the current theme).
    #[cfg(debug_assertions)]
    pub fn dot(&self) -> Option<Rgba> {
        if self.dot.isHidden() {
            return None;
        }
        *self.hue.borrow()
    }

    /// Where the hue dot starts (in the field's coordinates, `None` while hidden) and
    /// where the centred title text begins: the dot must end exactly at the text.
    #[cfg(debug_assertions)]
    pub fn dot_placement(&self) -> (Option<f64>, f64) {
        let bounds = self.field.bounds();
        let text_width = self.field.attributedStringValue().size().width;
        let text_x = (bounds.size.width - text_width) / 2.0;
        let dot_x = (!self.dot.isHidden()).then(|| self.dot.frame().origin.x);
        (dot_x, text_x)
    }

    /// The text the driver sees: `Some` only while the title is visible.
    #[cfg(debug_assertions)]
    pub fn text(&self) -> Option<String> {
        if self.field.isHidden() {
            return None;
        }
        self.shown.borrow().clone()
    }

    /// Centre the field in the header band of the terminal column. `sidebar_visible`
    /// decides the horizontal inset: the collapsed pane has the traffic lights over it.
    pub fn layout(&self, column: &NSView, sidebar_visible: bool) {
        let bounds = column.bounds();
        let inset = if sidebar_visible {
            INSET_PANE
        } else {
            INSET_COLLAPSED
        };
        let width = (bounds.size.width - 2.0 * inset).max(1.0);
        let top_gap = (theme::HEADER_HEIGHT - FIELD_HEIGHT) / 2.0;
        let y = bounds.size.height - theme::HEADER_HEIGHT + top_gap;
        self.field.setFrame(NSRect::new(
            NSPoint::new(inset, y),
            NSSize::new(width, FIELD_HEIGHT),
        ));
        // Stay pinned to the top edge and follow the column's width as it resizes.
        let masks =
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin;
        self.field.setAutoresizingMask(masks);
        self.place_dot();
    }

    /// Tokens: `type.title` in `text.header`, the muted gate over the terminal
    /// background (SPEC §3.2.5).
    pub fn apply_theme(&self) {
        let fonts = theme::fonts();
        let current = theme::current();
        self.field.setFont(Some(&fonts.title));
        self.field.setTextColor(Some(&current.text_header.ns()));
        self.place_dot();
    }
}
