//! Tabs sidebar: header `+`, the tab list and the footer gear (SPEC §3.3–3.4, §3.7).
//!
//! The sidebar is a view of the `TabStore` (SPEC §7.1.3b). `controller` is the table's data
//! source and delegate, `state` applies typed store changes row by row, `layout` is the pure
//! function that flattens the tab/sub-agent tree into rows and guides, `row` draws a tab,
//! `child_row` a nested sub-agent row, `marks` the vector agent marks, `guide` the hairline
//! connecting them, `table` reports hover/pressed, and `build` assembles the view hierarchy.

mod build;
mod child_row;
mod controller;
mod guide;
mod layout;
mod marks;
mod row;
mod state;
mod table;

use crate::tabs::{SharedStore, TabId};
use crate::theme::{self, Rgba};
use crate::widgets::IconButton;
use controller::SidebarController;
use objc2::DefinedClass;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::NSUserInterfaceItemIdentification;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSView, NSVisualEffectView};
#[cfg(debug_assertions)]
use objc2_foundation::NSPoint;
use objc2_foundation::{NSObjectProtocol, NSRect};
use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;

/// The sidebar view hierarchy handed to the window.
pub struct Sidebar {
    pub view: Retained<NSView>,
    plus_button: Retained<IconButton>,
    gear_button: Retained<IconButton>,
    controller: Retained<SidebarController>,
    _scroll_observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    effect: Retained<NSVisualEffectView>,
    /// Layout the rows were last built for; a change rebuilds them with new heights.
    applied_layout: Cell<theme::Layout>,
}

impl Sidebar {
    pub fn new(mtm: objc2::MainThreadMarker, store: Rc<SharedStore>, frame: NSRect) -> Rc<Sidebar> {
        let parts = build::build(mtm, store.clone(), frame);
        let controller = parts.controller;
        let observed = controller.clone();
        store.subscribe(move |change| observed.apply_change(change));

        // The driver's `expect-frame sidebar ...` finds the sidebar by this identifier.
        parts
            .root
            .setIdentifier(Some(&objc2_foundation::NSString::from_str("sidebar")));
        let sidebar = Rc::new(Sidebar {
            view: parts.root,
            plus_button: parts.plus,
            gear_button: parts.gear,
            controller,
            _scroll_observer: parts.scroll_observer,
            effect: parts.effect,
            applied_layout: Cell::new(theme::layout()),
        });
        sidebar.apply_theme();
        let weak = Rc::downgrade(&sidebar);
        theme::subscribe(move |_| {
            if let Some(sidebar) = weak.upgrade() {
                sidebar.apply_theme();
            }
        });
        sidebar.install_modifier_monitor();
        sidebar
    }

    /// Debug hook: reveal `id`'s working directory through the context menu's Reveal
    /// action, without driving the mouse (SPEC §11.4).
    #[cfg(debug_assertions)]
    pub fn debug_reveal_tab(&self, id: TabId) {
        self.controller.debug_reveal_tab(id);
    }

    /// Background and controls follow the theme; visible rows are re-applied in place.
    pub fn apply_theme(&self) {
        let theme = theme::current();
        let layout = theme::layout();
        self.effect.setHidden(!layout.vibrancy);
        let background = if layout.vibrancy {
            Rgba::CLEAR
        } else {
            theme.surface_sidebar
        };
        if let Some(layer) = self.view.layer() {
            layer.setBackgroundColor(Some(&background.cg()));
        }
        self.plus_button.refresh_theme();
        self.gear_button.refresh_theme();
        if self.applied_layout.replace(layout) == layout {
            self.controller.refresh_visible_rows();
        } else {
            self.controller.apply_layout();
        }
    }

    /// Debug aid: show the hover state on a row without a real mouse.
    #[cfg(debug_assertions)]
    pub fn debug_hover_row(&self, row: usize) {
        self.controller.debug_hover_row(row);
    }

    /// Debug aid for the input driver: whether `row`'s cell is still in its rename state.
    #[cfg(debug_assertions)]
    pub fn debug_row_editable(&self, row: usize) -> Option<bool> {
        let view =
            self.controller
                .table()?
                .viewAtColumn_row_makeIfNecessary(0, row as isize, false)?;
        view.downcast::<row::TabCellView>()
            .ok()
            .map(|cell| cell.is_editing())
    }

    /// Debug aid for the input driver: whether the pinned-group divider is drawn.
    #[cfg(debug_assertions)]
    pub fn debug_has_divider(&self) -> bool {
        self.controller.has_divider()
    }

    /// Debug aid: click a row (a nested row selects its parent tab) without a real mouse.
    #[cfg(debug_assertions)]
    pub fn debug_click_row(&self, row: usize) {
        self.controller.debug_click_row(row);
    }

    /// Debug aid for the input driver: the table's height for `row`.
    #[cfg(debug_assertions)]
    pub fn debug_row_height(&self, row: usize) -> Option<f64> {
        self.controller.debug_row_height(row)
    }

    /// Debug aid for the input driver: the centre of `row` in window coordinates.
    #[cfg(debug_assertions)]
    pub fn debug_row_point(&self, row: usize) -> Option<NSPoint> {
        self.controller.debug_row_point(row)
    }

    /// Debug aid for the input driver: the centre of tab `index`'s title field.
    #[cfg(debug_assertions)]
    pub fn debug_title_point(&self, index: usize) -> Option<NSPoint> {
        self.controller.debug_title_point(index)
    }

    /// Debug aid for the input driver: the rename field editor holds keyboard focus.
    #[cfg(debug_assertions)]
    pub fn debug_focus_is_field(&self) -> bool {
        self.controller.debug_focus_is_field()
    }

    /// Debug aid for the input driver: the close button shows on `row` (hover check).
    #[cfg(debug_assertions)]
    pub fn debug_close_visible(&self, row: usize) -> bool {
        let Some(table) = self.controller.table() else {
            return false;
        };
        let Some(view) = table.viewAtColumn_row_makeIfNecessary(0, row as isize, false) else {
            return false;
        };
        view.downcast::<row::TabCellView>()
            .is_ok_and(|cell| cell.close_visible())
    }

    /// Build the rows for the current store contents (initial population).
    pub fn sync(&self) {
        self.controller.reload_all();
    }

    pub fn begin_rename(&self, id: TabId) {
        self.controller.begin_rename(id);
    }

    /// The window gained or lost key status: the selected row dims when it is not key.
    pub fn set_window_key(&self, key: bool) {
        self.controller.set_window_key(key);
    }

    /// Show `1…9` hints in the trailing slot while ⌘ is held (SPEC §3.4.6).
    fn install_modifier_monitor(self: &Rc<Self>) {
        let controller = self.controller.clone();
        let handler = block2::RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit passes a valid event; it is returned unchanged.
            let flags = unsafe { event.as_ref() }.modifierFlags();
            controller.set_hints(flags.contains(NSEventModifierFlags::Command));
            event.as_ptr()
        });
        // SAFETY: the handler returns the event pointer it received.
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::FlagsChanged,
                &handler,
            )
        };
        *self.controller.ivars().modifier_monitor.borrow_mut() = monitor;
    }
}
