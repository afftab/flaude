//! A rounded floating container used for the exit banner and the link preview
//! (SPEC §3.7.5f): optional status dot, one label, optional text-only actions.

use crate::theme::{self, Rgba};
use crate::widgets::instant;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::*;

/// Gap between the dot, the label and the action buttons.
const ITEM_GAP: f64 = 10.0;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub struct Pill {
    pub view: Retained<NSView>,
    dot: Retained<CALayer>,
    label: Retained<NSTextField>,
    buttons: Vec<Retained<NSButton>>,
}

impl Pill {
    pub fn new(
        mtm: MainThreadMarker,
        with_dot: bool,
        actions: &[(&str, Sel)],
        target: Option<&AnyObject>,
    ) -> Pill {
        let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 10.0, 10.0));
        view.setWantsLayer(true);
        let layer = view.layer().expect("layer-backed");
        layer.setCornerRadius(theme::POPOVER_RADIUS);
        // SAFETY: reading a Core Animation constant.
        layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
        let dot = CALayer::new();
        dot.setCornerRadius(theme::DOT / 2.0);
        dot.setBounds(rect(0.0, 0.0, theme::DOT, theme::DOT));
        dot.setHidden(!with_dot);
        layer.addSublayer(&dot);
        let label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        view.addSubview(&label);
        let buttons = actions
            .iter()
            .map(|(title, action)| Self::make_button(mtm, title, *action, target))
            .collect::<Vec<_>>();
        for button in &buttons {
            view.addSubview(button);
        }
        view.setHidden(true);
        let pill = Pill {
            view,
            dot,
            label,
            buttons,
        };
        pill.apply_theme();
        pill
    }

    fn make_button(
        mtm: MainThreadMarker,
        title: &str,
        action: Sel,
        target: Option<&AnyObject>,
    ) -> Retained<NSButton> {
        // SAFETY: the target (app delegate) implements the action and outlives the pill.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                target,
                Some(action),
                mtm,
            )
        };
        button.setBordered(false);
        button
    }

    /// Colours and fonts from the current theme.
    pub fn apply_theme(&self) {
        let theme = theme::current();
        let fonts = theme::fonts();
        if let Some(layer) = self.view.layer() {
            layer.setBackgroundColor(Some(&theme.surface_popover.cg()));
        }
        self.label.setFont(Some(&fonts.banner));
        self.label.setTextColor(Some(&theme.text_strong.ns()));
        for button in &self.buttons {
            button.setFont(Some(&fonts.banner));
            button.setContentTintColor(Some(&theme.text_muted.ns()));
        }
    }

    pub fn set_text(&self, text: &str) {
        self.label.setStringValue(&NSString::from_str(text));
    }

    /// The pill's current text (the debug driver reads the notice pill).
    #[cfg(debug_assertions)]
    pub fn text(&self) -> String {
        self.label.stringValue().to_string()
    }

    pub fn set_truncation(&self, mode: NSLineBreakMode) {
        self.label.setLineBreakMode(mode);
    }

    /// Lay out `[dot] label [action · action]` (each width fitted) and return the pill size.
    pub fn layout(&self, dot_color: Option<Rgba>) -> NSSize {
        let label_size = self.label.fittingSize();
        let text_height = label_size.height.max(theme::TITLE_LINE);
        let height = text_height + 2.0 * theme::POPOVER_PAD_V;
        let mut x = theme::POPOVER_PAD_H;
        x += self.place_dot(dot_color, x, height);
        let label_width = label_size.width.ceil();
        let label_frame = rect(x, theme::POPOVER_PAD_V, label_width, text_height);
        self.label.setFrame(label_frame);
        x += label_width;
        for button in &self.buttons {
            x += ITEM_GAP;
            let width = button.fittingSize().width.ceil();
            button.setFrame(rect(x, theme::POPOVER_PAD_V, width, text_height));
            x += width;
        }
        NSSize::new(x + theme::POPOVER_PAD_H, height)
    }

    /// Position the dot and return how much horizontal space it took.
    fn place_dot(&self, color: Option<Rgba>, x: f64, height: f64) -> f64 {
        let Some(color) = color else {
            self.dot.setHidden(true);
            return 0.0;
        };
        self.dot.setBackgroundColor(Some(&color.cg()));
        self.dot.setHidden(false);
        let center = NSPoint::new(x + theme::DOT / 2.0, height / 2.0);
        instant(|| self.dot.setPosition(center));
        theme::DOT + ITEM_GAP
    }

    /// Cut the pill to `max_width` (plus its padding) by narrowing the label, which then
    /// truncates; the label keeps the position `layout` gave it (after the dot, if any).
    pub fn constrain_label_width(&self, size: NSSize, max_width: f64) -> f64 {
        let width = size
            .width
            .min((max_width + 2.0 * theme::POPOVER_PAD_H).max(1.0));
        let label = self.label.frame();
        let label_width = (width - label.origin.x - theme::POPOVER_PAD_H).max(0.0);
        self.label.setFrame(rect(
            label.origin.x,
            label.origin.y,
            label_width,
            label.size.height,
        ));
        width
    }
}
