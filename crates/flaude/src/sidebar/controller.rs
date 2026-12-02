//! `SidebarController`: the table's data source, delegate and action target.
//!
//! It holds no tab state of its own (SPEC §7.1.3b): rows are built from the `TabStore`, and
//! the helpers in `state.rs` keep the visible rows in step with store changes. A table row is
//! a tab or one of its nested sub-agent rows ([`RowKey`]); nested rows belong to their tab
//! for clicks, drags and the context menu (SPEC §3.9.4).

use super::child_row::ChildCellView;
use super::layout::RowKey;
use super::row::TabCellView;
use super::table::FlaudeTableView;
use crate::tabs::{SharedStore, Tab, TabId};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

/// The tab a context menu acts on: the one it opened on, as long as it is still live (a tab
/// closed while the menu was open makes every entry a no-op).
pub(super) fn context_target(
    opened_on: Option<TabId>,
    live: impl Fn(TabId) -> bool,
) -> Option<TabId> {
    opened_on.filter(|id| live(*id))
}

pub const DRAG_TYPE: &str = "dev.flaude.tab-row";
const CELL_IDENTIFIER: &str = "tab";
const CHILD_CELL_IDENTIFIER: &str = "child";

pub struct SidebarIvars {
    pub(super) store: Rc<SharedStore>,
    pub(super) table: OnceCell<Retained<FlaudeTableView>>,
    /// The flattened tab/child tree the table is showing (SPEC §3.9.4).
    pub(super) rows: RefCell<Vec<RowKey>>,
    pub(super) identifier: Retained<NSString>,
    pub(super) child_identifier: Retained<NSString>,
    pub(super) hovered: Cell<Option<RowKey>>,
    pub(super) pressed: Cell<Option<RowKey>>,
    pub(super) window_key: Cell<bool>,
    pub(super) hints: Cell<bool>,
    /// The tab the context menu opened on, by id (`None` when no row was hit).
    pub(super) context_tab: Cell<Option<TabId>>,
    pub(super) editing: Cell<Option<TabId>>,
    pub(super) cancel_edit: Cell<bool>,
    pub(super) modifier_monitor: RefCell<Option<Retained<AnyObject>>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeSidebarController"]
    #[ivars = SidebarIvars]
    pub struct SidebarController;

    impl SidebarController {
        /// Single click: activate the tab and give focus back to its terminal (SPEC §3.7.7).
        /// A nested row selects its parent tab.
        #[unsafe(method(rowClicked:))]
        fn row_clicked(&self, _sender: Option<&AnyObject>) {
            if let Some(row) = self.table().map(|table| table.clickedRow()) {
                self.activate_row(row);
            }
        }

        /// Double click renames a tab row; nested rows are not renameable.
        #[unsafe(method(doubleClicked:))]
        fn double_clicked(&self, _sender: Option<&AnyObject>) {
            if let Some(RowKey::Tab(id)) = self.clicked_key() {
                self.begin_rename(id);
            }
        }

        #[unsafe(method(ctxRename:))]
        fn ctx_rename(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.context_tab() {
                self.begin_rename(id);
            }
        }

        #[unsafe(method(ctxDuplicate:))]
        fn ctx_duplicate(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.context_tab() {
                crate::controller::ui_duplicate_tab(id);
            }
        }

        /// Promote a spawned tab to top level (SPEC §3.9.5).
        #[unsafe(method(ctxDetach:))]
        fn ctx_detach(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.context_tab() {
                crate::controller::ui_detach_tab(id);
            }
        }

        /// Pin or unpin the tab the menu opened on (SPEC §3.17.3).
        #[unsafe(method(ctxPin:))]
        fn ctx_pin(&self, _sender: Option<&AnyObject>) {
            let Some(id) = self.context_tab() else {
                return;
            };
            let pinned = self
                .ivars()
                .store
                .read(|store| store.get(id).is_some_and(|tab| tab.pinned));
            crate::controller::ui_set_pinned(id, !pinned);
        }

        /// A palette swatch (the item's tag is the slot, or [`COLOR_AUTOMATIC`]).
        #[unsafe(method(ctxColor:))]
        fn ctx_color(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else {
                return;
            };
            let tag = item.tag();
            let slot = (tag >= 0).then_some(tag as u8);
            if let Some(id) = self.context_tab() {
                crate::controller::ui_set_tab_color(id, slot);
            }
        }

        #[unsafe(method(ctxClose:))]
        fn ctx_close(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.context_tab() {
                crate::controller::ui_close_tab(id);
            }
        }

        #[unsafe(method(ctxCloseOthers:))]
        fn ctx_close_others(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.context_tab() {
                crate::controller::ui_close_others(id);
            }
        }

        #[unsafe(method(ctxCopyCwd:))]
        fn ctx_copy_cwd(&self, _sender: Option<&AnyObject>) {
            self.copy_cwd_of_context_tab();
        }

        #[unsafe(method(ctxReveal:))]
        fn ctx_reveal(&self, _sender: Option<&AnyObject>) {
            self.reveal_context_tab();
        }
    }

    unsafe impl NSObjectProtocol for SidebarController {}

    unsafe impl NSTableViewDataSource for SidebarController {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &NSTableView) -> isize {
            self.ivars().rows.borrow().len() as isize
        }

        /// Only tab rows are drag sources; nested rows are not (SPEC §3.9.4).
        #[unsafe(method_id(tableView:pasteboardWriterForRow:))]
        fn pasteboard_writer(
            &self,
            _table: &NSTableView,
            row: isize,
        ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            self.drag_item(row)
        }

        /// Drops go between tabs; a nested row is not a drop target. The dragged tab may
        /// only move among its siblings (SPEC §3.9.5).
        #[unsafe(method(tableView:validateDrop:proposedRow:proposedDropOperation:))]
        fn validate_drop(
            &self,
            table: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            row: isize,
            _operation: NSTableViewDropOperation,
        ) -> NSDragOperation {
            let allowed = self.is_own_drag(table, info) && self.drop_allowed(info, row);
            if !allowed {
                return NSDragOperation::None;
            }
            table.setDropRow_dropOperation(row, NSTableViewDropOperation::Above);
            NSDragOperation::Move
        }

        #[unsafe(method(tableView:acceptDrop:row:dropOperation:))]
        fn accept_drop(
            &self,
            _table: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            row: isize,
            _operation: NSTableViewDropOperation,
        ) -> bool {
            self.accept_drop_impl(info, row)
        }

        /// A finished drag may leave the pointer over a different row.
        #[unsafe(method(tableView:draggingSession:endedAtPoint:operation:))]
        fn drag_ended(
            &self,
            _table: &NSTableView,
            _session: &NSDraggingSession,
            _point: NSPoint,
            _operation: NSDragOperation,
        ) {
            self.refresh_hover_from_mouse();
        }
    }

    unsafe impl NSTableViewDelegate for SidebarController {
        /// Row heights differ by anatomy (SPEC §3.9.4): 40 for tabs, spawned tabs and sub-agents, 26 for `+N more`.
        #[unsafe(method(tableView:heightOfRow:))]
        fn height_of_row(&self, _table: &NSTableView, row: isize) -> f64 {
            self.row_height(row)
        }

        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_row(
            &self,
            table: &NSTableView,
            _column: Option<&NSTableColumn>,
            row: isize,
        ) -> Option<Retained<NSView>> {
            self.cell_for_row(table, row)
        }
    }

    unsafe impl NSControlTextEditingDelegate for SidebarController {
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _control: &NSControl, _text_view: &NSTextView, selector: Sel) -> bool {
            self.handle_edit_command(selector)
        }

        #[unsafe(method(controlTextDidEndEditing:))]
        fn end_editing(&self, notification: &NSNotification) {
            let field = notification
                .object()
                .and_then(|object| object.downcast::<NSTextField>().ok());
            self.finish_rename(field.as_deref());
        }
    }

    unsafe impl NSTextFieldDelegate for SidebarController {}

    unsafe impl NSMenuDelegate for SidebarController {
        /// The menu opens on the tab under the pointer, remembered by id: rows may shift
        /// (a sub-agent event, a tab closing) while it is open, and an index would then act
        /// on whatever row slid under it. Every entry is validated through the pure
        /// decision (SPEC §3.4.7), so nothing stays enabled that can do nothing.
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            let hit = self
                .ivars()
                .table
                .get()
                .and_then(|table| self.tab_at_row(table.clickedRow()));
            self.ivars().context_tab.set(hit);
            let state = self.context_state();
            for item in menu.itemArray().iter() {
                let enabled = crate::menu::context_command_for(item.action())
                    .map_or(state.on_tab, |command| {
                        crate::menu::context_enabled(state, command)
                    });
                item.setEnabled(enabled);
            }
            if !state.on_tab {
                return;
            }
            self.sync_pin_item(menu);
            let color = self
                .context_tab()
                .and_then(|id| self.tab(id))
                .map(|tab| tab.color);
            super::build::sync_color_menu(menu, color);
        }
    }
);

impl SidebarController {
    pub fn new(mtm: MainThreadMarker, store: Rc<SharedStore>) -> Retained<SidebarController> {
        let ivars = SidebarIvars {
            store,
            table: OnceCell::new(),
            rows: RefCell::new(Vec::new()),
            identifier: NSString::from_str(CELL_IDENTIFIER),
            child_identifier: NSString::from_str(CHILD_CELL_IDENTIFIER),
            hovered: Cell::new(None),
            pressed: Cell::new(None),
            window_key: Cell::new(true),
            hints: Cell::new(false),
            context_tab: Cell::new(None),
            editing: Cell::new(None),
            cancel_edit: Cell::new(false),
            modifier_monitor: RefCell::new(None),
        };
        let this = mtm.alloc::<SidebarController>().set_ivars(ivars);
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }

    pub(super) fn table(&self) -> Option<&Retained<FlaudeTableView>> {
        self.ivars().table.get()
    }

    /// The pasteboard item for dragging `row`: the tab's id (not its row), so the drop lands
    /// in tab order whatever rows the tabs' children occupy.
    fn drag_item(&self, row: isize) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
        let RowKey::Tab(id) = self.row_key_at(row)? else {
            return None;
        };
        let item = NSPasteboardItem::new();
        let drag_type = NSString::from_str(DRAG_TYPE);
        item.setString_forType(&NSString::from_str(&id.to_string()), &drag_type);
        Some(ProtocolObject::from_retained(item))
    }

    fn clicked_key(&self) -> Option<RowKey> {
        let row = self.table()?.clickedRow();
        self.row_key_at(row)
    }

    /// The tab a click on `row` selects, activated: itself for a tab row, the parent for a
    /// nested row (SPEC §3.9.4). Every click path ends here.
    pub(super) fn activate_row(&self, row: isize) {
        match self.row_key_at(row) {
            // A sub-agent row opens its transcript beside the terminal (SPEC §3.18).
            Some(RowKey::Child(tab, index)) => crate::controller::ui_open_subagent(tab, index),
            Some(key) => crate::controller::ui_activate(key.tab()),
            None => {}
        }
    }

    /// The tab the context menu acts on: the one it opened on (a nested row means its
    /// parent), while it still exists.
    fn context_tab(&self) -> Option<TabId> {
        context_target(self.ivars().context_tab.get(), |id| self.tab(id).is_some())
    }

    /// Debug hook: run the context menu's Reveal in Finder action on `id` — the same
    /// path `ctxReveal:` takes once the menu opened on that row, without driving the
    /// mouse (SPEC §11.4).
    #[cfg(debug_assertions)]
    pub(crate) fn debug_reveal_tab(&self, id: TabId) {
        if self.tab(id).is_none() {
            return;
        }
        self.ivars().context_tab.set(Some(id));
        self.reveal_context_tab();
    }

    /// Build or reuse the cell for `row` (SPEC §11.2b: rows are reused): a tab row or a
    /// nested row, each with its own reuse identifier.
    fn cell_for_row(&self, table: &NSTableView, row: isize) -> Option<Retained<NSView>> {
        let key = self.row_key_at(row)?;
        let tab = self
            .ivars()
            .store
            .read(|store| store.get(key.tab()).cloned())?;
        let visual = self.visual_for(key);
        let view: Retained<NSView> = match key {
            RowKey::Tab(_) => self.tab_cell(table, &tab, visual).into_super(),
            RowKey::Child(..) | RowKey::More(_) => {
                self.child_cell(table, &tab, key, visual).into_super()
            }
        };
        Some(view)
    }

    fn tab_cell(
        &self,
        table: &NSTableView,
        tab: &Tab,
        visual: super::row::RowVisual,
    ) -> Retained<TabCellView> {
        let identifier = &self.ivars().identifier;
        // SAFETY: plain AppKit call; no owner is passed.
        let reused = unsafe { table.makeViewWithIdentifier_owner(identifier, None) };
        let cell = match reused.and_then(|view| view.downcast::<TabCellView>().ok()) {
            Some(cell) => cell,
            None => {
                let cell = TabCellView::new(self.mtm());
                cell.setIdentifier(Some(identifier));
                cell
            }
        };
        cell.configure(tab, visual);
        cell
    }

    fn child_cell(
        &self,
        table: &NSTableView,
        tab: &Tab,
        key: RowKey,
        visual: super::row::RowVisual,
    ) -> Retained<ChildCellView> {
        let identifier = &self.ivars().child_identifier;
        // SAFETY: plain AppKit call; no owner is passed.
        let reused = unsafe { table.makeViewWithIdentifier_owner(identifier, None) };
        let cell = match reused.and_then(|view| view.downcast::<ChildCellView>().ok()) {
            Some(cell) => cell,
            None => {
                let cell = ChildCellView::new(self.mtm());
                cell.setIdentifier(Some(identifier));
                cell
            }
        };
        cell.configure(tab, key, visual);
        cell
    }

    /// The pin entry names the tab's state (SPEC §3.17.3).
    fn sync_pin_item(&self, menu: &NSMenu) {
        let pinned = self
            .context_tab()
            .and_then(|id| self.tab(id))
            .is_some_and(|tab| tab.pinned);
        let title = if pinned { "Unpin Tab" } else { "Pin Tab" };
        for item in menu.itemArray().iter() {
            if item.action() == Some(sel!(ctxPin:)) {
                item.setTitle(&NSString::from_str(title));
            }
        }
    }

    /// The snapshot the context menu's entries are validated against (SPEC §3.4.7): the
    /// tab the menu opened on, its pin and parent state, and how many tabs Close Others
    /// would close (the pinned bookmarks are spared, §3.17.3).
    fn context_state(&self) -> crate::menu::ContextMenuState {
        let Some(id) = self.context_tab() else {
            return crate::menu::ContextMenuState::default();
        };
        let has_parent = self
            .ivars()
            .store
            .read(|store| store.get(id).is_some_and(|tab| tab.parent.is_some()));
        let listed: Vec<(TabId, bool)> = self.ivars().store.read(|store| {
            store
                .tabs()
                .iter()
                .map(|tab| (tab.id, tab.pinned))
                .collect()
        });
        let others = crate::controller::close_others_targets(&listed, id);
        crate::menu::ContextMenuState {
            on_tab: true,
            has_parent,
            others_closeable: others.len(),
        }
    }

    fn copy_cwd_of_context_tab(&self) {
        let Some(id) = self.context_tab() else { return };
        let cwd = self
            .ivars()
            .store
            .read(|store| store.get(id).map(|tab| tab.cwd.clone()));
        if let Some(cwd) = cwd {
            crate::clipboard::write_text(&cwd.to_string_lossy());
        }
    }

    fn reveal_context_tab(&self) {
        let Some(id) = self.context_tab() else { return };
        let cwd = self
            .ivars()
            .store
            .read(|store| store.get(id).map(|tab| tab.cwd.clone()));
        let Some(cwd) = cwd else { return };
        crate::controller::platform::reveal_in_finder(&cwd);
    }

    /// Only our own tab rows may be dropped.
    fn is_own_drag(&self, table: &NSTableView, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
        let Some(source) = info.draggingSource() else {
            return false;
        };
        let table_object: &AnyObject = table.as_ref();
        std::ptr::eq(
            &*source as *const AnyObject,
            table_object as *const AnyObject,
        )
    }

    /// The tab being dragged, from the pasteboard.
    fn dragged_tab(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> Option<TabId> {
        let pasteboard = info.draggingPasteboard();
        let drag_type = NSString::from_str(DRAG_TYPE);
        let text = pasteboard.stringForType(&drag_type)?;
        uuid::Uuid::parse_str(&text.to_string()).ok().map(TabId)
    }

    /// Whether the dragged tab may be dropped at `row`.
    fn drop_allowed(&self, info: &ProtocolObject<dyn NSDraggingInfo>, row: isize) -> bool {
        let Some(dragged) = self.dragged_tab(info) else {
            return false;
        };
        let Some(spot) = self.drop_spot(row) else {
            return false;
        };
        self.ivars()
            .store
            .read(|store| store.can_drop(dragged, spot))
    }

    fn accept_drop_impl(&self, info: &ProtocolObject<dyn NSDraggingInfo>, row: isize) -> bool {
        let Some(dragged) = self.dragged_tab(info) else {
            return false;
        };
        let Some(spot) = self.drop_spot(row) else {
            return false;
        };
        self.ivars()
            .store
            .update(|store| store.drop_at(dragged, spot))
    }

    fn handle_edit_command(&self, selector: Sel) -> bool {
        if selector != sel!(cancelOperation:) {
            return false;
        }
        self.ivars().cancel_edit.set(true);
        // Resigning the field editor fires controlTextDidEndEditing:.
        if let Some(window) = self.table().and_then(|table| table.window()) {
            window.makeFirstResponder(None);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::context_target;
    use crate::tabs::TabId;

    #[test]
    fn the_menu_acts_on_the_tab_it_opened_on_while_it_lives() {
        let id = TabId::new();
        let live = |wanted: TabId| wanted == id;
        assert_eq!(context_target(Some(id), live), Some(id));
        // closed while the menu was open: nothing to act on
        assert_eq!(context_target(Some(id), |_| false), None);
        // opened below the last row: no target at all
        assert_eq!(context_target(None, live), None);
    }
}
