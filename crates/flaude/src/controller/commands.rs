//! Menu-level commands (SPEC §6.5): each one resolves its target tab, then calls the
//! matching entry point on the controller.

use super::Controller;
use crate::status::TabStatus;
use crate::tabs::TabId;

impl Controller {
    /// ⌃Tab / ⌃⇧Tab: move the selection by `offset`, wrapping around.
    pub fn step_tab(&self, offset: isize) {
        let target = self.store.read(|store| store.neighbor(offset));
        tracing::debug!("step_tab {offset} -> {target:?}");
        if let Some(id) = target {
            self.activate(id);
        }
    }

    /// ⌘⌥↑ / ⌘⌥↓: reorder the active tab by `offset`.
    pub fn move_active_tab(&self, offset: isize) {
        let Some(id) = self.active_id() else { return };
        self.store.update(|store| store.move_by(id, offset));
    }

    /// ⌘1…⌘8 select that tab; ⌘9 the last one.
    pub fn go_to_shortcut(&self, number: usize) {
        let target = self.store.read(|store| {
            if number >= 9 {
                store.last()
            } else {
                store.nth(number)
            }
        });
        if let Some(id) = target {
            self.activate(id);
        }
    }

    /// ⌘⇧R: rename the active tab in place (reveals the sidebar if it is collapsed).
    pub fn begin_rename_active(&self) {
        let Some(id) = self.active_id() else { return };
        if self.window.sidebar_collapsed() {
            self.window.toggle_sidebar();
        }
        self.window.sidebar.begin_rename(id);
    }

    /// Run a Ghostty binding action on the active surface (clear screen, font size, …).
    pub fn run_binding(&self, action: &str) {
        if let Some(surface) = self.active_surface() {
            surface.binding_action(action);
        }
    }

    /// ⌘J: jump to the next tab that needs input after the active one, wrapping (SPEC §7.7.5).
    pub fn jump_to_needs_input(&self) {
        let (statuses, active) = self.store.read(|store| {
            let statuses: Vec<_> = store
                .tabs()
                .iter()
                .map(|tab| (tab.id, tab.status))
                .collect();
            (statuses, store.active())
        });
        match next_needing_input(&statuses, active) {
            Some(id) => self.activate(id),
            None => crate::controller::platform::system_beep(),
        }
    }
}

/// The first tab after `active` (wrapping, excluding `active` itself) whose status is
/// `NeedsInput`.
pub fn next_needing_input(statuses: &[(TabId, TabStatus)], active: Option<TabId>) -> Option<TabId> {
    let start = active
        .and_then(|id| statuses.iter().position(|(tab, _)| *tab == id))
        .map_or(0, |index| index + 1);
    let count = statuses.len();
    (0..count)
        .map(|offset| statuses[(start + offset) % count])
        .find(|(tab, status)| *status == TabStatus::NeedsInput && Some(*tab) != active)
        .map(|(tab, _)| tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(statuses: &[TabStatus]) -> Vec<(TabId, TabStatus)> {
        statuses
            .iter()
            .map(|status| (TabId::new(), *status))
            .collect()
    }

    #[test]
    fn picks_next_after_active_and_wraps() {
        use TabStatus::{Idle, NeedsInput};
        let list = tabs(&[NeedsInput, Idle, NeedsInput, Idle]);
        assert_eq!(next_needing_input(&list, Some(list[0].0)), Some(list[2].0));
        assert_eq!(next_needing_input(&list, Some(list[2].0)), Some(list[0].0));
        assert_eq!(next_needing_input(&list, Some(list[3].0)), Some(list[0].0));
    }

    #[test]
    fn none_when_nothing_else_needs_input() {
        use TabStatus::{Done, Idle, NeedsInput};
        let list = tabs(&[Idle, Done]);
        assert_eq!(next_needing_input(&list, Some(list[0].0)), None);
        let only_active = tabs(&[NeedsInput, Idle]);
        assert_eq!(
            next_needing_input(&only_active, Some(only_active[0].0)),
            None
        );
        assert_eq!(next_needing_input(&[], None), None);
    }

    #[test]
    fn without_an_active_tab_starts_at_the_top() {
        use TabStatus::{Idle, NeedsInput};
        let list = tabs(&[Idle, NeedsInput]);
        assert_eq!(next_needing_input(&list, None), Some(list[1].0));
    }
}
