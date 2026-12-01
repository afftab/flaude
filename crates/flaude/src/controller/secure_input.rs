//! Secure keyboard input (SECURE_INPUT action, e.g. while a program shows a password prompt).
//!
//! macOS secure event input is a global, reference-counted switch, so it is only applied while
//! Flaude is the active app and is always released on deactivation and quit. The request
//! belongs to the tab whose program made it, and every tab's request is remembered until its
//! tab closes, restarts or withdraws it: libghostty reports SECURE_INPUT only when its
//! password flag CHANGES, so a request dropped on a tab switch would never be re-sent, and
//! returning to a password prompt would leave secure input off. What applies is re-derived
//! on every switch, focus change and request instead: the ACTIVE tab's request only.

use super::Controller;
use super::platform::set_secure_input;
use crate::tabs::TabId;

/// The tabs whose programs currently want secure input.
#[derive(Debug, Default, PartialEq)]
pub struct SecureRequests {
    tabs: Vec<TabId>,
}

impl SecureRequests {
    /// Record `tab`'s request (or its withdrawal); whether the set changed.
    pub fn set(&mut self, tab: TabId, wanted: bool) -> bool {
        let before = self.tabs.clone();
        if wanted {
            if !self.tabs.contains(&tab) {
                self.tabs.push(tab);
            }
        } else {
            self.tabs.retain(|other| *other != tab);
        }
        before != self.tabs
    }

    /// Whether `tab` is asking.
    pub fn contains(&self, tab: TabId) -> bool {
        self.tabs.contains(&tab)
    }

    /// `tab` went away (closed or restarted): its request goes with it.
    pub fn forget(&mut self, tab: TabId) -> bool {
        let before = self.tabs.len();
        self.tabs.retain(|other| *other != tab);
        before != self.tabs.len()
    }

    /// Whether secure input applies right now: the tab the user is looking at asked,
    /// and the app is frontmost. A background tab's request must not capture the typing
    /// of the tab in front, and the set itself is never changed by a switch.
    pub fn should_apply(&self, active: Option<TabId>, app_active: bool) -> bool {
        app_active && active.is_some_and(|tab| self.tabs.contains(&tab))
    }
}

impl Controller {
    /// A program in `tab` asked for (or no longer needs) secure input.
    pub(crate) fn set_secure_input_wanted(&self, tab: TabId, mode: Option<bool>) {
        let mut requests = self.secure_wanted.borrow_mut();
        let wanted = mode.unwrap_or(!requests.contains(tab));
        requests.set(tab, wanted);
        drop(requests);
        self.apply_secure_input();
    }

    /// Bring the real macOS state in line with "the active tab wants it and the app is
    /// active". Every switch, app focus change and request re-derives this; the remembered
    /// requests themselves are untouched.
    pub(crate) fn apply_secure_input(&self) {
        let active = self.active_id();
        let should_apply = self
            .secure_wanted
            .borrow()
            .should_apply(active, self.app_active.get());
        if self.secure_applied.replace(should_apply) != should_apply {
            set_secure_input(should_apply);
        }
    }

    /// `tab` closed or restarted: its request must not keep secure input on.
    pub(crate) fn forget_secure_input(&self, tab: TabId) {
        if self.secure_wanted.borrow_mut().forget(tab) {
            self.apply_secure_input();
        }
    }

    /// Quit: never leave secure input enabled behind.
    pub(crate) fn release_secure_input(&self) {
        if self.secure_applied.replace(false) {
            set_secure_input(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SecureRequests;
    use crate::tabs::TabId;

    /// Only the active tab's request applies, and only while the app is frontmost
    /// (libghostty re-sends nothing, so the requests are remembered here).
    #[test]
    fn only_the_active_tabs_request_applies_in_the_foreground() {
        let (a, b, c) = (TabId::new(), TabId::new(), TabId::new());
        let mut requests = SecureRequests::default();
        assert!(!requests.should_apply(Some(a), true), "nothing asked yet");
        assert!(requests.set(a, true));
        assert!(!requests.set(a, true), "asking again changes nothing");
        // the app is in the background: even the active tab's request does not apply
        assert!(!requests.should_apply(Some(a), false));
        assert!(requests.should_apply(Some(a), true));
        // a background tab asks too: what applies for the tab in front is unchanged, and
        // a tab that never asked (c active) stays unprotected-irrelevant: nothing applies
        assert!(requests.set(b, true));
        assert!(requests.should_apply(Some(a), true));
        assert!(!requests.should_apply(Some(c), true));
    }

    /// Switching away from a and back: its request was REMEMBERED, so it applies again.
    #[test]
    fn a_tabs_request_survives_a_switch_away_and_back() {
        let (a, b) = (TabId::new(), TabId::new());
        let mut requests = SecureRequests::default();
        assert!(requests.set(a, true));
        // b is in front and never asked: nothing applies for it
        assert!(!requests.should_apply(Some(b), true));
        // back on a: the remembered request applies again
        assert!(requests.should_apply(Some(a), true));
    }

    /// A tab that withdraws its request, or closes, stops asking.
    #[test]
    fn a_withdrawn_or_closed_tab_loses_its_request() {
        let (a, b) = (TabId::new(), TabId::new());
        let mut requests = SecureRequests::default();
        assert!(requests.set(a, true));
        assert!(requests.set(b, true));
        // a withdraws: only b's request is left
        assert!(requests.set(a, false));
        assert!(!requests.should_apply(Some(a), true));
        assert!(requests.should_apply(Some(b), true));
        // a closed tab's request goes with it
        assert!(requests.forget(b));
        assert!(!requests.should_apply(Some(b), true));
        assert!(!requests.forget(b), "nothing to forget");
        assert!(!requests.should_apply(Some(a), true));
    }
}
