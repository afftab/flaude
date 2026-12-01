//! Find (SPEC §6, ⌘F): Ghostty owns the search; the controller mirrors its state per tab and
//! drives the find pill. Typing is debounced before a new search is started.

use super::platform::defer_after;
use super::{Controller, with_controller};
use crate::tabs::TabId;
use std::rc::Rc;
use std::time::Duration;

/// Delay between the last keystroke in the find field and the search it starts.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);

/// What Ghostty has told us about a tab's active search.
#[derive(Clone, Debug, Default)]
pub struct SearchState {
    pub needle: String,
    pub total: Option<i64>,
    pub selected: Option<i64>,
}

impl Controller {
    /// START_SEARCH: open the pill for `id` (shown only if it is the active tab).
    pub fn search_started(&self, id: TabId, needle: String) {
        let Some(runtime) = self.runtime(id) else {
            return;
        };
        *runtime.search.borrow_mut() = Some(SearchState {
            needle,
            ..SearchState::default()
        });
        if self.active_id() == Some(id) {
            self.sync_find_pill();
            self.window.focus_find();
        }
    }

    /// END_SEARCH: close the pill and hand focus back to the terminal. A debounce still
    /// pending is cancelled as well: once the search ended, a late `search:<text>` from a
    /// timer armed while typing must not start a hidden one (a `search:` binding with no
    /// active search starts a new search thread and emits no START_SEARCH, so there would
    /// be no pill and no counts — nothing visible to end it with).
    pub fn search_ended(&self, id: TabId) {
        self.search_generation.set(self.search_generation.get() + 1);
        let Some(runtime) = self.runtime(id) else {
            return;
        };
        *runtime.search.borrow_mut() = None;
        if self.active_id() == Some(id) {
            self.sync_find_pill();
            self.focus_terminal();
        }
    }

    pub fn search_total(&self, id: TabId, total: i64) {
        self.update_search(id, |state| state.total = Some(total));
    }

    pub fn search_selected(&self, id: TabId, selected: i64) {
        self.update_search(id, |state| state.selected = Some(selected));
    }

    fn update_search(&self, id: TabId, change: impl FnOnce(&mut SearchState)) {
        let Some(runtime) = self.runtime(id) else {
            return;
        };
        if let Some(state) = runtime.search.borrow_mut().as_mut() {
            change(state);
        }
        if self.active_id() == Some(id) {
            self.sync_find_pill();
        }
    }

    /// Make the pill reflect the active tab's search state (called on every tab switch).
    pub(crate) fn sync_find_pill(&self) {
        let state = self
            .active_runtime()
            .and_then(|runtime| runtime.search.borrow().clone());
        match state {
            Some(state) => {
                self.window.show_find(&state.needle);
                self.window.set_find_counts(state.total, state.selected);
            }
            None => self.window.hide_find(),
        }
    }

    /// ⌘F: start a search, or move the caret back into the pill if it is already open.
    pub fn begin_find(&self) {
        if self.window.find_visible() {
            self.window.focus_find();
            return;
        }
        self.run_binding("start_search");
    }

    /// The find field changed: search once typing pauses. The binding runs on the active
    /// surface, so the search only runs if the tab active while typing still is.
    pub fn find_text_changed(self: &Rc<Self>, text: String) {
        let generation = self.search_generation.get() + 1;
        self.search_generation.set(generation);
        let typed_in = self.active_id();
        let controller = self.clone();
        defer_after(SEARCH_DEBOUNCE, move || {
            let still_current = search_is_current(
                controller.search_generation.get(),
                generation,
                controller.active_id(),
                typed_in,
            );
            if still_current {
                #[cfg(debug_assertions)]
                controller
                    .debug_find_searches
                    .set(controller.debug_find_searches.get() + 1);
                controller.run_binding(&format!("search:{text}"));
            }
        });
    }

    /// ⌘G / Return (`backwards = false`), ⌘⇧G / ⇧Return (`true`).
    pub fn find_navigate(&self, backwards: bool) {
        let direction = if backwards { "previous" } else { "next" };
        self.run_binding(&format!("navigate_search:{direction}"));
    }

    /// Esc or the close button. The pending debounced search is cancelled (see
    /// [`Controller::search_ended`]): nothing typed may start a hidden search after the
    /// pill closed.
    pub fn find_close(&self) {
        self.search_generation.set(self.search_generation.get() + 1);
        self.run_binding("end_search");
        if let Some(id) = self.active_id() {
            self.search_ended(id);
        }
    }
}

/// Whether a debounced search may still run: no newer keystroke came in, and the tab it
/// was typed in is still the active one (the binding would otherwise search the new tab).
fn search_is_current(
    generation_now: u64,
    generation_typed: u64,
    active: Option<TabId>,
    typed_in: Option<TabId>,
) -> bool {
    generation_now == generation_typed && active == typed_in
}

pub fn find_text_changed(text: String) {
    with_controller(|controller| controller.find_text_changed(text));
}

pub fn find_navigate(backwards: bool) {
    with_controller(|controller| controller.find_navigate(backwards));
}

pub fn find_next() {
    find_navigate(false);
}

pub fn find_previous() {
    find_navigate(true);
}

pub fn find_close() {
    with_controller(|controller| controller.find_close());
}

#[cfg(test)]
mod tests {
    use super::search_is_current;
    use crate::tabs::TabId;

    #[test]
    fn a_debounced_search_only_runs_for_the_tab_it_was_typed_in() {
        let tab = TabId::new();
        assert!(search_is_current(3, 3, Some(tab), Some(tab)));
        // a newer keystroke superseded this one
        assert!(!search_is_current(4, 3, Some(tab), Some(tab)));
        // the user switched tabs while the debounce ran: not on the new tab
        let other = TabId::new();
        assert!(!search_is_current(3, 3, Some(other), Some(tab)));
        assert!(!search_is_current(3, 3, None, Some(tab)));
    }
}
