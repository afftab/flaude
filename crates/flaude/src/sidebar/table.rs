//! `FlaudeTableView`: the tab list. Reports hover and pressed rows to the sidebar controller
//! (SPEC §3.7.7); selection is never used (SPEC §7.1.3b). It hosts the sub-agent guide view
//! behind its rows (SPEC §3.9.4).

use super::controller::SidebarController;
use super::guide::GuideView;
use objc2::rc::{Retained, Weak};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;

pub struct TableIvars {
    controller: RefCell<Option<Weak<SidebarController>>>,
    /// The sub-agent guide, behind every row and scrolling with them.
    guide: Retained<GuideView>,
}

define_class!(
    // SAFETY: NSTableView subclass without Drop.
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeTableView"]
    #[ivars = TableIvars]
    pub struct FlaudeTableView;

    impl FlaudeTableView {
        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            self.install_tracking_area();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.report_hover(Some(event));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.report_hover(Some(event));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.report_hover(None);
        }

        /// Track the pressed row while the mouse is down (super runs the click/drag loop).
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            self.with_controller(|controller| controller.set_pressed_at(Some(point)));
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
            self.with_controller(|controller| controller.set_pressed_at(None));
        }

        /// Never become first responder: keyboard focus stays with the terminal.
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            false
        }

    }

    unsafe impl NSObjectProtocol for FlaudeTableView {}
);

impl FlaudeTableView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<FlaudeTableView> {
        let ivars = TableIvars {
            controller: RefCell::new(None),
            guide: GuideView::new(mtm),
        };
        let this = mtm.alloc::<FlaudeTableView>().set_ivars(ivars);
        // SAFETY: NSTableView designated initialiser.
        let view: Retained<FlaudeTableView> =
            unsafe { msg_send![super(this), initWithFrame: frame] };
        view.install_guide();
        view
    }

    /// Behind the rows, following the table's size.
    fn install_guide(&self) {
        let guide = &self.ivars().guide;
        guide.setFrame(self.bounds());
        guide.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        self.addSubview_positioned_relativeTo(guide, NSWindowOrderingMode::Below, None);
    }

    pub fn guide(&self) -> &Retained<GuideView> {
        &self.ivars().guide
    }

    pub fn set_controller(&self, controller: &Retained<SidebarController>) {
        *self.ivars().controller.borrow_mut() = Some(Weak::from_retained(controller));
    }

    fn with_controller(&self, f: impl FnOnce(&SidebarController)) {
        let controller = self
            .ivars()
            .controller
            .borrow()
            .as_ref()
            .and_then(|weak| weak.load());
        if let Some(controller) = controller {
            f(&controller);
        }
    }

    /// One tracking area over the visible rect; it follows scrolling by itself.
    fn install_tracking_area(&self) {
        for area in self.trackingAreas().iter() {
            self.removeTrackingArea(&area);
        }
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: owner is the table, which implements the mouse tracking methods above.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(self),
                None,
            )
        };
        self.addTrackingArea(&area);
    }

    fn report_hover(&self, event: Option<&NSEvent>) {
        let point = event.map(|event| self.convertPoint_fromView(event.locationInWindow(), None));
        self.with_controller(|controller| controller.set_hover_at(point));
    }
}
