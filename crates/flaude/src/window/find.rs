//! The find pill (SPEC §3.7.5f, §6): a floating, top-right container with a search field,
//! a result counter, previous/next buttons and a close button. Styled with theme tokens only.

use crate::theme;
use crate::widgets::{HoverFill, IconButton, IconSpec};
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::*;

const PILL_WIDTH: f64 = 320.0;
const COUNT_WIDTH: f64 = 56.0;
const ITEM_GAP: f64 = 4.0;
/// Hit circle of the small buttons inside the pill.
const BUTTON_SIZE: f64 = 20.0;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// Text for the result counter: `3/17`, `0` when nothing matched, empty before any search.
pub fn format_count(total: Option<i64>, selected: Option<i64>) -> String {
    match (total, selected) {
        (Some(0), _) => "0".to_string(),
        (Some(total), Some(selected)) if selected >= 0 => format!("{}/{total}", selected + 1),
        (Some(total), _) => format!("-/{total}"),
        (None, _) => String::new(),
    }
}

define_class!(
    // SAFETY: NSObject subclass without ivars or Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeFindDelegate"]
    struct FindDelegate;

    unsafe impl NSObjectProtocol for FindDelegate {}

    unsafe impl NSControlTextEditingDelegate for FindDelegate {
        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, notification: &NSNotification) {
            let Some(object) = notification.object() else {
                return;
            };
            let Some(field) = object.downcast_ref::<NSTextField>() else {
                return;
            };
            crate::controller::find_text_changed(field.stringValue().to_string());
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _control: &NSControl, _text_view: &NSTextView, selector: Sel) -> bool {
            self.handle_command(selector)
        }
    }

    unsafe impl NSTextFieldDelegate for FindDelegate {}
);

impl FindDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<FindDelegate> {
        let this = mtm.alloc::<FindDelegate>().set_ivars(());
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }

    /// Return → next (⇧Return → previous); Esc closes. Everything else is normal typing.
    fn handle_command(&self, selector: Sel) -> bool {
        if selector == sel!(insertNewline:) {
            let app = NSApplication::sharedApplication(self.mtm());
            let shift = app
                .currentEvent()
                .is_some_and(|event| event.modifierFlags().contains(NSEventModifierFlags::Shift));
            crate::controller::find_navigate(shift);
            return true;
        }
        if selector == sel!(cancelOperation:) {
            crate::controller::find_close();
            return true;
        }
        false
    }
}

pub struct FindPill {
    pub view: Retained<NSView>,
    field: Retained<NSTextField>,
    count: Retained<NSTextField>,
    buttons: [Retained<IconButton>; 3],
    // Kept alive: NSTextField only holds its delegate weakly.
    _delegate: Retained<FindDelegate>,
}

fn make_button(
    mtm: MainThreadMarker,
    symbol: &'static str,
    on_click: fn(),
) -> Retained<IconButton> {
    let spec = IconSpec {
        symbol,
        point_size: theme::ICON_SMALL,
        diameter: BUTTON_SIZE,
        hover_fill: HoverFill::Hover,
    };
    IconButton::new(mtm, &spec, on_click)
}

impl FindPill {
    pub fn new(mtm: MainThreadMarker) -> FindPill {
        let delegate = FindDelegate::new(mtm);
        let height = theme::TITLE_LINE + 2.0 * theme::POPOVER_PAD_V;
        let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, PILL_WIDTH, height));
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(theme::POPOVER_RADIUS);
            // SAFETY: reading a Core Animation constant.
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
        }
        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), NSRect::ZERO);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setPlaceholderString(Some(&NSString::from_str("Find")));
        // SAFETY: the delegate is retained by `FindPill` for as long as the field exists.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        let count = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        count.setAlignment(NSTextAlignment::Right);
        let buttons = [
            make_button(mtm, "chevron.up", crate::controller::find_previous),
            make_button(mtm, "chevron.down", crate::controller::find_next),
            make_button(mtm, "xmark", crate::controller::find_close),
        ];
        view.addSubview(&field);
        view.addSubview(&count);
        for button in &buttons {
            view.addSubview(button);
        }
        view.setHidden(true);
        let pill = FindPill {
            view,
            field,
            count,
            buttons,
            _delegate: delegate,
        };
        pill.apply_theme();
        pill
    }

    fn layout(&self) {
        let height = self.view.frame().size.height;
        let mut right = PILL_WIDTH - theme::POPOVER_PAD_H;
        let button_y = (height - BUTTON_SIZE) / 2.0;
        for button in self.buttons.iter().rev() {
            right -= BUTTON_SIZE;
            button.setFrame(rect(right, button_y, BUTTON_SIZE, BUTTON_SIZE));
            right -= ITEM_GAP;
        }
        right -= COUNT_WIDTH;
        let count_y = theme::POPOVER_PAD_V + self.counter_baseline_shift();
        self.count
            .setFrame(rect(right, count_y, COUNT_WIDTH, theme::TITLE_LINE));
        right -= ITEM_GAP;
        let field_width = right - theme::POPOVER_PAD_H;
        let field_frame = rect(
            theme::POPOVER_PAD_H,
            theme::POPOVER_PAD_V,
            field_width,
            theme::TITLE_LINE,
        );
        self.field.setFrame(field_frame);
    }

    /// Colours and fonts from the current theme.
    pub fn apply_theme(&self) {
        let theme = theme::current();
        let fonts = theme::fonts();
        if let Some(layer) = self.view.layer() {
            layer.setBackgroundColor(Some(&theme.surface_popover.cg()));
        }
        self.field.setFont(Some(&fonts.banner));
        self.field.setTextColor(Some(&theme.text_strong.ns()));
        self.count.setFont(Some(&fonts.hint));
        self.count.setTextColor(Some(&theme.text_muted.ns()));
        for button in &self.buttons {
            button.refresh_theme();
        }
        self.layout();
    }

    /// How far the counter must move up so its baseline matches the field's: both are centred
    /// in the same line box but use different font sizes.
    fn counter_baseline_shift(&self) -> f64 {
        let fonts = theme::fonts();
        let baseline = |font: &NSFont| {
            let text_height = font.ascender() - font.descender();
            (theme::TITLE_LINE - text_height) / 2.0 - font.descender()
        };
        baseline(&fonts.banner) - baseline(&fonts.hint)
    }

    pub fn size(&self) -> NSSize {
        self.view.frame().size
    }

    /// The text in the field right now (the input driver's `expect-find-text`).
    #[cfg(debug_assertions)]
    pub fn field_text(&self) -> String {
        self.field.stringValue().to_string()
    }

    pub fn is_visible(&self) -> bool {
        !self.view.isHidden()
    }

    pub fn show(&self, needle: &str) {
        if self.field.stringValue().to_string() != needle {
            self.field.setStringValue(&NSString::from_str(needle));
        }
        self.view.setHidden(false);
    }

    pub fn hide(&self) {
        self.view.setHidden(true);
    }

    pub fn set_counts(&self, total: Option<i64>, selected: Option<i64>) {
        let text = format_count(total, selected);
        self.count.setStringValue(&NSString::from_str(&text));
    }

    /// Put the caret in the field with its text selected.
    pub fn focus(&self, window: &NSWindow) {
        window.makeFirstResponder(Some(&self.field));
        // SAFETY: plain AppKit call.
        unsafe { self.field.selectText(None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_text() {
        assert_eq!(format_count(None, None), "");
        assert_eq!(format_count(Some(0), None), "0");
        assert_eq!(format_count(Some(17), Some(2)), "3/17");
        assert_eq!(format_count(Some(17), None), "-/17");
        assert_eq!(format_count(Some(17), Some(-1)), "-/17");
    }
}
