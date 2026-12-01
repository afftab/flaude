//! Keeping the visible rows in step with the `TabStore` (SPEC §7.1.3b/c, §3.7.7, §3.9).
//!
//! Store changes arrive as typed events and are applied granularly: an update touches only
//! that tab's rows, and inserts/removes/moves use the table's animated row APIs. The rows
//! are the tab/child tree flattened by `layout`; sub-agents are not separate data, they are
//! derived from their tab, so a tab's children move with it and vanish with it. Hover and
//! pressed state are tracked here (they are view-local); everything else is read from the
//! store.

use super::child_row::ChildCellView;
use super::controller::SidebarController;
use super::layout::{self, Options, RowKey, RowKind};
use super::row::{RowVisual, TabCellView};
use crate::tabs::{DropSpot, Fields, StoreChange, Tab, TabId};
use crate::theme;
use crate::widgets::reduce_motion;
use block2::RcBlock;
use objc2::DefinedClass;
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::*;
use objc2_foundation::*;
use std::ptr::NonNull;

/// Number of tab rows that get a positional ⌘ number hint (⌘9 belongs to the last tab).
const HINT_ROWS: usize = 9;

/// The ⌘ number a tab's row shows while ⌘ is held (SPEC §3.4.6, §6.5): the first eight
/// rows carry their position (⌘1…⌘8 go to that tab), and the LAST tab carries `9`
/// (⌘9 = last tab). With 10+ tabs the rows in between carry no hint — ⌘9 would not
/// select them, so a badge there would lie. The chord and the badge always agree.
fn hint_number(index: usize, total: usize) -> Option<usize> {
    if index + 1 < HINT_ROWS {
        return Some(index + 1);
    }
    (index + 1 == total).then_some(9)
}

/// Whether the window under the pointer is `own`: a hover re-derived from the mouse
/// location must not light a row that another window covers.
fn pointer_over_window(window_at_point: isize, own: isize) -> bool {
    window_at_point == own
}

/// Whether ⌘ is held right now (the hints follow the modifier, SPEC §3.4.6).
fn command_held() -> bool {
    NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command)
}

fn index_set(indexes: &[usize]) -> Retained<NSMutableIndexSet> {
    let set = NSMutableIndexSet::new();
    for &index in indexes {
        set.addIndex(index);
    }
    set
}

/// Same rows (a reorder), as opposed to rows added or removed.
fn same_keys(before: &[RowKey], after: &[RowKey]) -> bool {
    before.len() == after.len() && before.iter().all(|key| after.contains(key))
}

/// Sequential `(from, to)` moves that turn `before` into `after` when each is applied to the
/// order the table shows at that moment. Walking the target order and pulling each row into
/// place never disturbs the rows already placed before it.
pub(super) fn move_script(before: &[RowKey], after: &[RowKey]) -> Vec<(usize, usize)> {
    let mut shown = before.to_vec();
    let mut moves = Vec::new();
    for (to, wanted) in after.iter().enumerate() {
        let Some(from) = shown.iter().position(|key| key == wanted) else {
            continue;
        };
        if from == to {
            continue;
        }
        let key = shown.remove(from);
        shown.insert(to, key);
        moves.push((from, to));
    }
    moves
}

impl SidebarController {
    // --- row model ----------------------------------------------------------------------

    /// The rows the table shows right now (the tree as of the last applied change).
    pub(super) fn rows(&self) -> Vec<RowKey> {
        self.ivars().rows.borrow().clone()
    }

    /// The flattened tree the store describes at this moment.
    fn compute_rows(&self) -> Vec<RowKey> {
        self.ivars()
            .store
            .read(|store| layout::row_keys(store.tabs(), &Options::current()))
    }

    pub(super) fn row_key_at(&self, row: isize) -> Option<RowKey> {
        let index = usize::try_from(row).ok()?;
        self.ivars().rows.borrow().get(index).copied()
    }

    /// The tab a row belongs to: itself, or the parent of a nested row.
    pub(super) fn tab_at_row(&self, row: isize) -> Option<TabId> {
        self.row_key_at(row).map(RowKey::tab)
    }

    /// The row of a tab's own (root) cell.
    pub(super) fn row_of(&self, id: TabId) -> Option<isize> {
        let row = self
            .ivars()
            .rows
            .borrow()
            .iter()
            .position(|key| *key == RowKey::Tab(id))?;
        Some(row as isize)
    }

    /// Height of a table row, including the gap below it (the table stacks these). A spawned
    /// tab keeps its 40 pt row even when the sidebar is compact (SPEC §3.9.5).
    pub(super) fn row_height(&self, row: isize) -> f64 {
        let kind = match self.row_key_at(row) {
            Some(RowKey::Tab(id)) => self.ivars().store.read(|store| {
                store
                    .get(id)
                    .map_or(RowKind::Tab, |tab| layout::kind_of(tab, &theme::layout()))
            }),
            Some(key) => key.kind(),
            None => RowKind::Tab,
        };
        layout::cell_height(kind)
    }

    /// Where a drop at `row` would place a tab (SPEC §3.9.4, §3.9.5): before a real tab's
    /// row, or at the end when dropped below the last row.
    pub(super) fn drop_spot(&self, row: isize) -> Option<DropSpot> {
        let rows = self.rows();
        let index = usize::try_from(row).ok()?;
        if index >= rows.len() {
            return Some(DropSpot::End);
        }
        layout::drop_spot(rows.get(index).copied())
    }

    pub(super) fn tab(&self, id: TabId) -> Option<Tab> {
        self.ivars().store.read(|store| store.get(id).cloned())
    }

    /// How a row should look right now, derived from the store plus local hover state. A
    /// nested row is never selected and carries no ⌘ hint.
    pub(super) fn visual_for(&self, key: RowKey) -> RowVisual {
        let ivars = self.ivars();
        let (selected, hint) = match key {
            RowKey::Tab(id) => {
                let (active, index, total) = ivars
                    .store
                    .read(|store| (store.active(), store.index_of(id), store.tabs().len()));
                let hint = match index {
                    Some(index) if ivars.hints.get() => hint_number(index, total),
                    _ => None,
                };
                (active == Some(id), hint)
            }
            _ => (false, None),
        };
        RowVisual {
            selected,
            hover: ivars.hovered.get() == Some(key),
            pressed: ivars.pressed.get() == Some(key),
            window_key: ivars.window_key.get(),
            hint,
        }
    }

    /// The live root cell of `id`, if its row is currently built.
    fn cell(&self, id: TabId) -> Option<Retained<TabCellView>> {
        let row = self.row_of(id)?;
        let view = self
            .table()?
            .viewAtColumn_row_makeIfNecessary(0, row, false)?;
        view.downcast::<TabCellView>().ok()
    }

    /// Re-derive one row's visual state and push it to its cell.
    fn refresh_row(&self, key: RowKey) {
        let row = self
            .ivars()
            .rows
            .borrow()
            .iter()
            .position(|other| *other == key);
        let (Some(row), Some(table)) = (row, self.table()) else {
            return;
        };
        let Some(view) = table.viewAtColumn_row_makeIfNecessary(0, row as isize, false) else {
            return;
        };
        let Some(tab) = self.tab(key.tab()) else {
            return;
        };
        let visual = self.visual_for(key);
        if let Ok(cell) = view.clone().downcast::<TabCellView>() {
            cell.set_visual(visual, &tab);
        } else if let Ok(cell) = view.downcast::<ChildCellView>() {
            cell.set_visual(visual);
        }
    }

    fn refresh_tab_cell(&self, id: TabId) {
        self.refresh_row(RowKey::Tab(id));
    }

    // --- store changes ----------------------------------------------------------------

    pub fn apply_change(&self, change: StoreChange) {
        let before = self.rows();
        let after = self.compute_rows();
        if !same_keys(&before, &after) {
            self.cancel_edit_if_removed(&after);
        }
        self.install_rows(&before, &after);
        match change {
            StoreChange::Updated(id, fields) => {
                self.update_row(id, fields);
                // The guides follow a tab's anatomy (a promoted or detached tab); the
                // divider follows the pinned group, which a pin in place changes without a move.
                if fields.intersects(Fields::PARENT | Fields::PIN) {
                    self.refresh_guide(true);
                }
            }
            StoreChange::Activated { old, new } => self.activate_rows(old, new),
            StoreChange::Inserted(_) | StoreChange::Removed(_) | StoreChange::Moved { .. } => {}
        }
        self.refresh_hover_from_mouse();
    }

    /// Make the table show `after`: animated inserts/removes for rows that appear or go away,
    /// animated moves when the same rows change order. The row model is updated first: the
    /// table asks the data source for the final state while it animates.
    fn install_rows(&self, before: &[RowKey], after: &[RowKey]) {
        let structural = !same_keys(before, after);
        *self.ivars().rows.borrow_mut() = after.to_vec();
        if structural {
            self.replace_rows(before, after);
            // The ⌘ hints depend on the row index AND the tab count (the last tab carries
            // `9`), so already-built cells re-derive after any structural change
            // (SPEC §3.4.6); the row model above is current.
            if self.ivars().hints.get() {
                self.refresh_all_visuals();
            }
        } else if before != after {
            self.move_rows(before, after);
        }
    }

    fn animation_options(&self, slide: NSTableViewAnimationOptions) -> NSTableViewAnimationOptions {
        if reduce_motion() {
            NSTableViewAnimationOptions::EffectNone
        } else {
            NSTableViewAnimationOptions::EffectFade | slide
        }
    }

    /// Run `changes` inside an animation group of `LIST_SECS` (SPEC §3.7.6).
    fn animate_rows(&self, changes: impl Fn() + 'static) {
        let duration = if reduce_motion() {
            0.0
        } else {
            theme::LIST_SECS
        };
        let block = RcBlock::new(move |context: NonNull<NSAnimationContext>| {
            // SAFETY: AppKit passes a valid context for the duration of the block.
            unsafe { context.as_ref() }.setDuration(duration);
            changes();
        });
        NSAnimationContext::runAnimationGroup(&block);
    }

    /// Rows were added and/or removed (a tab, or a tab's sub-agents): one batch of animated
    /// removes at their old indexes and inserts at their new ones. Deletion indexes refer to
    /// the displayed state, insertion indexes to the final one (NSTableView batch semantics).
    fn replace_rows(&self, before: &[RowKey], after: &[RowKey]) {
        let Some(table) = self.table().cloned() else {
            return;
        };
        let removed: Vec<usize> = before
            .iter()
            .enumerate()
            .filter(|(_, key)| !after.contains(key))
            .map(|(index, _)| index)
            .collect();
        let inserted: Vec<usize> = after
            .iter()
            .enumerate()
            .filter(|(_, key)| !before.contains(key))
            .map(|(index, _)| index)
            .collect();
        let remove = index_set(&removed);
        let insert = index_set(&inserted);
        let slide_up = self.animation_options(NSTableViewAnimationOptions::SlideUp);
        let slide_down = self.animation_options(NSTableViewAnimationOptions::SlideDown);
        self.animate_rows(move || {
            table.beginUpdates();
            if !removed.is_empty() {
                table.removeRowsAtIndexes_withAnimation(&remove, slide_up);
            }
            if !inserted.is_empty() {
                table.insertRowsAtIndexes_withAnimation(&insert, slide_down);
            }
            table.endUpdates();
        });
        self.refresh_guide(true);
    }

    /// The same rows in a new order. `moveRowAtIndex:toIndex:` is applied one row at a time
    /// to the state the table currently shows, so the moves are a script that walks the target
    /// order: whatever belongs at `to` is pulled from wherever it is now (a tab and its
    /// children travel together because each of their rows is pulled in turn).
    fn move_rows(&self, before: &[RowKey], after: &[RowKey]) {
        let Some(table) = self.table().cloned() else {
            return;
        };
        let moves = move_script(before, after);
        self.animate_rows(move || {
            for &(from, to) in &moves {
                table.moveRowAtIndex_toIndex(from as isize, to as isize);
            }
        });
        if self.ivars().hints.get() {
            self.refresh_all_visuals();
        }
        self.refresh_guide(true);
    }

    /// Granular refresh of everything the change touched for one tab (SPEC §7.1.3c): its own
    /// cell for the fields named, and each of its nested rows (they derive from `tab.agent`).
    fn update_row(&self, id: TabId, fields: Fields) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        if let Some(cell) = self.cell(id) {
            // While the tab is being renamed the cell keeps the user's text; everything
            // else the change names (status, agent, cwd, pin, colour) is applied.
            let editing = self.ivars().editing.get() == Some(id);
            let applied = if editing {
                fields.without(Fields::TITLE)
            } else {
                fields
            };
            cell.update(&tab, applied);
        }
        // A promoted or detached tab changes anatomy, and a root row is one line or two
        // depending on its title, folder, agent and status (SPEC §3.4.1): its row height may
        // change even when its cell is not built (scrolled out of view), so the table is told
        // regardless. Asking again when nothing changed is harmless.
        let shapes_the_row =
            Fields::PARENT | Fields::TITLE | Fields::CWD | Fields::AGENT | Fields::STATUS;
        if fields.intersects(shapes_the_row) {
            self.note_row_height(id);
        }
        let keys: Vec<RowKey> = self
            .rows()
            .into_iter()
            .filter(|key| matches!(key, RowKey::Child(_, _) | RowKey::More(_)) && key.tab() == id)
            .collect();
        for key in keys {
            self.refresh_child_row(&tab, key);
        }
    }

    /// A row's anatomy changed (a promoted or detached tab); its height may have changed too.
    fn note_row_height(&self, id: TabId) {
        let (Some(row), Some(table)) = (self.row_of(id), self.table()) else {
            return;
        };
        table.noteHeightOfRowsWithIndexesChanged(&index_set(&[row as usize]));
    }

    fn refresh_child_row(&self, tab: &Tab, key: RowKey) {
        let row = self
            .ivars()
            .rows
            .borrow()
            .iter()
            .position(|other| *other == key);
        let (Some(row), Some(table)) = (row, self.table()) else {
            return;
        };
        let Some(view) = table.viewAtColumn_row_makeIfNecessary(0, row as isize, false) else {
            return;
        };
        if let Ok(cell) = view.downcast::<ChildCellView>() {
            cell.update(tab, self.visual_for(key));
        }
    }

    /// Selected row follows `TabStore.active` (SPEC §3.7.7); nothing uses table selection.
    fn activate_rows(&self, old: Option<TabId>, new: Option<TabId>) {
        for id in old.into_iter().chain(new) {
            self.refresh_tab_cell(id);
        }
        if let Some(new) = new {
            self.scroll_to(new);
        }
        self.refresh_hover_from_mouse();
    }

    fn scroll_to(&self, id: TabId) {
        let (Some(row), Some(table)) = (self.row_of(id), self.table()) else {
            return;
        };
        table.scrollRowToVisible(row);
    }

    /// The guide and the pinned-group divider behind the rows, from the pure layout.
    fn refresh_guide(&self, animate: bool) {
        let Some(table) = self.table() else { return };
        let layout = self
            .ivars()
            .store
            .read(|store| layout::layout(store.tabs(), &Options::current()));
        table.guide().set_layout(&layout, animate);
    }

    /// Initial population and theme changes: rebuild the visible rows once.
    pub fn reload_all(&self) {
        let Some(table) = self.table() else { return };
        *self.ivars().rows.borrow_mut() = self.compute_rows();
        table.reloadData();
        self.refresh_guide(false);
    }

    /// The row height or content changed (`sidebar.compact` / `show_cwd` / `show_subagents`):
    /// rebuild the rows.
    pub fn apply_layout(&self) {
        let Some(table) = self.table() else { return };
        *self.ivars().rows.borrow_mut() = self.compute_rows();
        table.setRowHeight(theme::layout().cell_height());
        table.reloadData();
        self.refresh_guide(false);
    }

    /// Re-apply theme colours and fonts to the visible rows without rebuilding the list.
    pub fn refresh_visible_rows(&self) {
        let Some(table) = self.table() else { return };
        let visible = table.rowsInRect(table.visibleRect());
        let keys = self.rows();
        for row in visible.location..visible.location + visible.length {
            let Some(key) = keys.get(row).copied() else {
                continue;
            };
            let Some(tab) = self.tab(key.tab()) else {
                continue;
            };
            let Some(view) = table.viewAtColumn_row_makeIfNecessary(0, row as isize, false) else {
                continue;
            };
            let visual = self.visual_for(key);
            if let Ok(cell) = view.clone().downcast::<TabCellView>() {
                cell.configure(&tab, visual);
            } else if let Ok(cell) = view.downcast::<ChildCellView>() {
                cell.configure(&tab, key, visual);
            }
        }
        table.guide().refresh_theme();
    }

    /// Re-derive every built row's visual state (hints depend on the row index).
    fn refresh_all_visuals(&self) {
        for key in self.rows() {
            self.refresh_row(key);
        }
    }

    // --- window key, ⌘ hints ----------------------------------------------------------

    pub fn set_window_key(&self, key: bool) {
        if self.ivars().window_key.replace(key) == key {
            return;
        }
        // The flags-changed event for a ⌘ released in another app never arrives here, so the
        // hints would stay on until the next ⌘ press: they go off with the window, and come
        // back on only if ⌘ is held when the window becomes key again (⌘Tab).
        if key {
            self.set_hints(command_held());
        } else {
            self.set_hints(false);
        }
        if let Some(active) = self.ivars().store.read(|store| store.active()) {
            self.refresh_tab_cell(active);
        }
    }

    pub fn set_hints(&self, shown: bool) {
        if self.ivars().hints.replace(shown) == shown {
            return;
        }
        self.refresh_all_visuals();
    }

    // --- hover and pressed ------------------------------------------------------------

    fn row_key_at_table_point(&self, point: NSPoint) -> Option<RowKey> {
        let table = self.table()?;
        if !NSPointInRect(point, table.visibleRect()) {
            return None;
        }
        self.row_key_at(table.rowAtPoint(point))
    }

    fn set_hovered(&self, key: Option<RowKey>) {
        let previous = self.ivars().hovered.replace(key);
        if previous == key {
            return;
        }
        for changed in previous.into_iter().chain(key) {
            self.refresh_row(changed);
        }
    }

    #[cfg(debug_assertions)]
    pub fn debug_hover_row(&self, row: usize) {
        let key = self.row_key_at(row as isize);
        self.set_hovered(key);
    }

    /// Debug aid: what a click on `row` does, through the same path as `rowClicked:`.
    #[cfg(debug_assertions)]
    pub fn debug_click_row(&self, row: usize) {
        self.activate_row(row as isize);
    }

    /// Debug aid for the input driver: the height the table gives `row` (`expect-row-height`).
    #[cfg(debug_assertions)]
    pub fn debug_row_height(&self, row: usize) -> Option<f64> {
        let table = self.table()?;
        if row as isize >= table.numberOfRows() {
            return None;
        }
        // The table's own height for the row: the layout's row height plus the 2 pt gap
        // between rows (SPEC §3.7.4), which the sidebar folds into every row.
        Some(table.rectOfRow(row as isize).size.height)
    }

    /// Debug aid for the input driver: the centre of `row`, in window coordinates.
    #[cfg(debug_assertions)]
    pub fn debug_row_point(&self, row: usize) -> Option<NSPoint> {
        let table = self.table()?;
        let rect = table.rectOfRow(row as isize);
        let in_window = table.convertRect_toView(rect, None);
        Some(NSPoint::new(
            in_window.origin.x + in_window.size.width / 2.0,
            in_window.origin.y + in_window.size.height / 2.0,
        ))
    }

    /// Debug aid for the input driver: the centre of tab `index`'s title field, in window
    /// coordinates (`click-title`).
    #[cfg(debug_assertions)]
    pub fn debug_title_point(&self, index: usize) -> Option<NSPoint> {
        let id = self
            .ivars()
            .store
            .read(|store| store.tabs().get(index).map(|tab| tab.id))?;
        let row = self.row_of(id)?;
        let table = self.table()?;
        let view = table.viewAtColumn_row_makeIfNecessary(0, row, false)?;
        let cell = view.downcast::<TabCellView>().ok()?;
        let rect = cell.convertRect_toView(cell.title_frame(), None);
        Some(NSPoint::new(
            rect.origin.x + rect.size.width / 2.0,
            rect.origin.y + rect.size.height / 2.0,
        ))
    }

    /// Debug aid for the input driver: a field editor for the rename field holds focus.
    #[cfg(debug_assertions)]
    pub fn debug_focus_is_field(&self) -> bool {
        let Some(window) = self.table().and_then(|table| table.window()) else {
            return false;
        };
        let editing = self.ivars().editing.get().is_some();
        let field_editor = window
            .firstResponder()
            .is_some_and(|responder| responder.downcast::<NSTextView>().is_ok());
        editing && field_editor
    }

    /// Hover from a mouse event (`None` = the mouse left the table).
    pub fn set_hover_at(&self, point: Option<NSPoint>) {
        let key = point.and_then(|point| self.row_key_at_table_point(point));
        self.set_hovered(key);
    }

    /// Pressed row while the mouse is down (`None` = released).
    pub fn set_pressed_at(&self, point: Option<NSPoint>) {
        let key = point.and_then(|point| self.row_key_at_table_point(point));
        let previous = self.ivars().pressed.replace(key);
        if previous == key {
            return;
        }
        for changed in previous.into_iter().chain(key) {
            self.refresh_row(changed);
        }
        if key.is_none() {
            self.refresh_hover_from_mouse();
        }
    }

    /// Recompute hover from where the mouse really is: after scroll, drag, close and tab
    /// switches the pointer may sit over a different row without any mouse event (SPEC §3.7.7).
    /// Another window may now cover the pointer: nothing hovers then.
    pub fn refresh_hover_from_mouse(&self) {
        let Some(table) = self.table() else { return };
        let Some(window) = table.window() else {
            self.set_hovered(None);
            return;
        };
        let in_window = window.mouseLocationOutsideOfEventStream();
        let on_screen = window.convertPointToScreen(in_window);
        let under_pointer =
            NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(on_screen, 0, self.mtm());
        if !pointer_over_window(under_pointer, window.windowNumber()) {
            self.set_hovered(None);
            return;
        }
        let point = table.convertPoint_fromView(in_window, None);
        let key = self.row_key_at_table_point(point);
        self.set_hovered(key);
    }

    // --- inline rename ------------------------------------------------------------------

    pub(super) fn begin_rename(&self, id: TabId) {
        let Some(cell) = self.cell(id) else { return };
        let Some(table) = self.table() else { return };
        // Another title is still being edited (a rename opened from the context menu while a
        // field is active): that edit is committed to its own tab before the field editor
        // moves on, so its text never lands on this one.
        if let Some(current) = self.ivars().editing.take() {
            let cancelled = self.ivars().cancel_edit.replace(false);
            self.settle_edit(current, None, cancelled);
        }
        self.ivars().editing.set(Some(id));
        self.ivars().cancel_edit.set(false);
        let delegate: &ProtocolObject<dyn NSTextFieldDelegate> = ProtocolObject::from_ref(self);
        cell.begin_edit(delegate, table.window().as_deref());
    }

    /// `controlTextDidEndEditing:` for `field`: when it is the edit in progress, commit (or
    /// cancel) it and hand focus back to the terminal. A notification from another field (the
    /// previous edit winding down after a new one began) is left alone.
    pub(super) fn finish_rename(&self, field: Option<&NSTextField>) {
        let Some(id) = self.ivars().editing.get() else {
            return;
        };
        if let (Some(field), Some(cell)) = (field, self.cell(id))
            && !cell.owns_title_field(field)
        {
            return;
        }
        let cancelled = self.ivars().cancel_edit.replace(false);
        self.ivars().editing.set(None);
        self.settle_edit(id, field, cancelled);
        // Focus moves back to the terminal after the field editor has fully resigned:
        // inside `controlTextDidEndEditing:` the editor is still winding down, and a
        // re-entrant `makeFirstResponder:` is undone by its teardown (verified with real
        // events through the input driver).
        crate::controller::defer(crate::controller::ui_focus_terminal);
    }

    /// End the edit of `id`: its text goes to its tab unless cancelled, and its cell is put
    /// back to a plain row (not editable, no delegate, no pressed background). `field` is
    /// the field the edit ended in when the cell is no longer built.
    fn settle_edit(&self, id: TabId, field: Option<&NSTextField>, cancelled: bool) {
        // End the field editor's session first, with no edit on record: the
        // `controlTextDidEndEditing:` it posts is ignored, instead of ending whatever edit
        // starts next (a rename begun while another is open), and the field is editable
        // again for it.
        if let Some(window) = self.table().and_then(|table| table.window())
            && window
                .firstResponder()
                .is_some_and(|responder| responder.downcast::<NSTextView>().is_ok())
        {
            window.makeFirstResponder(None);
        }
        let cell = self.cell(id);
        let text = cell
            .as_ref()
            .map(|cell| cell.edited_text())
            .or_else(|| field.map(|field| field.stringValue().to_string()));
        if let Some(text) = text.filter(|_| !cancelled) {
            self.ivars().store.update(|store| store.rename(id, &text));
        }
        let Some(cell) = cell else {
            return;
        };
        cell.end_edit();
        if let Some(tab) = self.tab(id) {
            cell.configure(&tab, self.visual_for(RowKey::Tab(id)));
        }
    }

    /// The tab whose title is being edited goes away (`after` is the new row list): its
    /// cell may be reused for another row, so it must not stay editable with a delegate and
    /// the pressed background.
    fn cancel_edit_if_removed(&self, after: &[RowKey]) {
        let Some(id) = self.ivars().editing.get() else {
            return;
        };
        if after.contains(&RowKey::Tab(id)) {
            return;
        }
        let cancelled = self.ivars().cancel_edit.replace(false);
        self.ivars().editing.set(None);
        self.settle_edit(id, None, cancelled);
    }

    /// Whether the pinned-group divider is drawn (the input driver's `expect-divider`).
    #[cfg(debug_assertions)]
    pub fn has_divider(&self) -> bool {
        self.table()
            .is_some_and(|table| table.guide().has_divider())
    }
}

#[cfg(test)]
mod tests {
    use super::hint_number;
    use super::*;

    fn keys(n: usize) -> Vec<RowKey> {
        (0..n)
            .map(|i| RowKey::Child(TabId(uuid::Uuid::from_u128(i as u128 + 1)), 0))
            .collect()
    }

    fn apply(before: &[RowKey], moves: &[(usize, usize)]) -> Vec<RowKey> {
        let mut shown = before.to_vec();
        for &(from, to) in moves {
            let key = shown.remove(from);
            shown.insert(to, key);
        }
        shown
    }

    #[test]
    fn a_covering_window_ends_the_hover() {
        assert!(pointer_over_window(7, 7), "the pointer is over this window");
        assert!(
            !pointer_over_window(9, 7),
            "another window is above the pointer"
        );
        // no window at all (0) is not this one either
        assert!(!pointer_over_window(0, 7));
    }

    /// The badge and the chord agree (SPEC §3.4.6, §6.5): rows 1–8 show their position,
    /// the last tab shows `9`, and the rows in between (10+ tabs) show nothing.
    #[test]
    fn the_hint_agrees_with_the_chord_that_selects_the_tab() {
        // rows 1..8 carry their position, whatever the count
        assert_eq!(hint_number(0, 12), Some(1));
        assert_eq!(hint_number(7, 12), Some(8));
        // row 9 of 12 shows nothing: ⌘9 goes to the last tab, not to this row
        assert_eq!(hint_number(8, 12), None);
        assert_eq!(hint_number(10, 12), None);
        // the last tab carries 9
        assert_eq!(hint_number(11, 12), Some(9));
        // with exactly nine tabs the ninth row IS the last one and still shows 9
        assert_eq!(hint_number(8, 9), Some(9));
        // with fewer than nine tabs the last row shows its position (⌘N selects it too)
        assert_eq!(hint_number(4, 5), Some(5));
    }

    #[test]
    fn move_scripts_reach_the_target_order() {
        let before = keys(5);
        // a tab with two children moves down past one tab
        let after = vec![before[0], before[4], before[1], before[2], before[3]];
        let moves = move_script(&before, &after);
        assert_eq!(apply(&before, &moves), after);
        assert_eq!(moves, [(4, 1)]);
        // ... and back up
        let moves = move_script(&after, &before);
        assert_eq!(apply(&after, &moves), before);
        assert_eq!(moves, [(2, 1), (3, 2), (4, 3)]);
        // the last group jumps to the top
        let target = vec![before[3], before[4], before[0], before[1], before[2]];
        let moves = move_script(&before, &target);
        assert_eq!(apply(&before, &moves), target);
        // identical orders need no moves
        assert!(move_script(&before, &before).is_empty());
    }
}
