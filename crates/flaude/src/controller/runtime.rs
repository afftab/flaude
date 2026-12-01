//! The live pieces of a tab: its `TerminalView` and its Ghostty surface.

use crate::ghostty::{Surface, SurfaceHandle};
use crate::terminal_view::TerminalView;
use objc2::rc::Retained;
use std::cell::RefCell;

pub struct TabRuntime {
    // Declared first so the surface is freed before the view is released.
    pub(super) surface: RefCell<Option<Surface>>,
    pub(super) view: RefCell<Retained<TerminalView>>,
    /// The tab's active search, mirrored from Ghostty's START/END/TOTAL/SELECTED actions.
    pub(super) search: RefCell<Option<super::search::SearchState>>,
}

impl TabRuntime {
    pub fn new(view: Retained<TerminalView>, surface: Surface) -> TabRuntime {
        TabRuntime {
            surface: RefCell::new(Some(surface)),
            view: RefCell::new(view),
            search: RefCell::new(None),
        }
    }

    pub fn view(&self) -> Retained<TerminalView> {
        self.view.borrow().clone()
    }

    pub fn handle(&self) -> Option<SurfaceHandle> {
        self.surface
            .borrow()
            .as_ref()
            .map(|surface| surface.handle())
    }

    /// Push a colour scheme to the tab's surface (and its record; read by the debug driver).
    pub fn set_color_scheme(&self, dark: bool) {
        if let Some(surface) = self.surface.borrow().as_ref() {
            surface.set_color_scheme(dark);
        }
    }

    /// The colour scheme last pushed to the tab's surface (`None` once it is gone).
    #[cfg(debug_assertions)]
    pub fn color_scheme_is_dark(&self) -> Option<bool> {
        self.surface
            .borrow()
            .as_ref()
            .map(|surface| surface.color_scheme_is_dark())
    }
}

impl Drop for TabRuntime {
    fn drop(&mut self) {
        let view = self.view.borrow();
        view.set_surface(None);
        view.removeFromSuperview();
    }
}
