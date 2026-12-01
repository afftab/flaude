//! `FlaudeSplitView`: an `NSSplitView` whose divider is invisible (SPEC §3.7.1b).

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSColor, NSSplitView};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};

define_class!(
    // SAFETY: NSSplitView subclass without ivars or Drop.
    #[unsafe(super(NSSplitView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeSplitView"]
    pub struct FlaudeSplitView;

    impl FlaudeSplitView {
        /// No visible divider; the delegate widens its hit area.
        #[unsafe(method(drawDividerInRect:))]
        fn draw_divider_in_rect(&self, _rect: NSRect) {}

        #[unsafe(method_id(dividerColor))]
        fn divider_color(&self) -> Retained<NSColor> {
            NSColor::clearColor()
        }
    }

    unsafe impl NSObjectProtocol for FlaudeSplitView {}
);

impl FlaudeSplitView {
    pub fn new(mtm: MainThreadMarker, size: NSSize) -> Retained<FlaudeSplitView> {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), size);
        // SAFETY: NSView designated initialiser.
        unsafe { msg_send![mtm.alloc::<FlaudeSplitView>(), initWithFrame: frame] }
    }
}
