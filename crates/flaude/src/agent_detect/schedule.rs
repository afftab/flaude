//! Coalescing detection triggers into at most one check per tab per [`INTERVAL`] (SPEC §3.10.2).
//!
//! A trigger for a tab without a pending deadline checks at once and arms a one-shot
//! deadline; triggers arriving before it fires are folded into it. Pure bookkeeping: the
//! controller runs the timer (`defer_after`) and calls back into [`DetectSchedule::settle`].

use crate::tabs::TabId;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Minimum spacing between two checks of one tab.
pub const INTERVAL: Duration = Duration::from_millis(150);

/// What a trigger leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Check now; the tab's deadline carries this generation.
    Check(u64),
    /// A check is already scheduled for the tab.
    Coalesced,
}

/// What an armed deadline means once it fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    /// A newer deadline (or `forget`) replaced this one: do nothing.
    Stale,
    /// Nothing arrived since the check: the tab is idle again.
    Idle,
    /// A trigger was folded into this deadline: check again.
    Rerun,
}

#[derive(Default)]
pub struct DetectSchedule {
    generation: Cell<u64>,
    /// Tabs with an armed deadline, by generation.
    armed: RefCell<HashMap<TabId, u64>>,
    /// Tabs whose trigger arrived while their deadline was armed.
    folded: RefCell<HashSet<TabId>>,
}

impl DetectSchedule {
    /// Register a trigger for `id` (SPEC §3.10.2).
    pub fn trigger(&self, id: TabId) -> Trigger {
        let mut armed = self.armed.borrow_mut();
        if armed.contains_key(&id) {
            self.folded.borrow_mut().insert(id);
            return Trigger::Coalesced;
        }
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        armed.insert(id, generation);
        Trigger::Check(generation)
    }

    /// The deadline armed with `generation` fired.
    pub fn settle(&self, id: TabId, generation: u64) -> Settlement {
        let mut armed = self.armed.borrow_mut();
        if armed.get(&id) != Some(&generation) {
            return Settlement::Stale;
        }
        armed.remove(&id);
        if self.folded.borrow_mut().remove(&id) {
            return Settlement::Rerun;
        }
        Settlement::Idle
    }

    /// The tab is gone: forget its deadline and folded triggers.
    pub fn forget(&self, id: TabId) {
        self.armed.borrow_mut().remove(&id);
        self.folded.borrow_mut().remove(&id);
    }

    /// Detection was switched off: forget every tab.
    pub fn clear(&self) {
        self.armed.borrow_mut().clear();
        self.folded.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab() -> TabId {
        TabId(uuid::Uuid::new_v4())
    }

    #[test]
    fn an_idle_tab_checks_at_once_and_arms_a_deadline() {
        let schedule = DetectSchedule::default();
        let id = tab();
        let Trigger::Check(generation) = schedule.trigger(id) else {
            panic!("first trigger checks at once");
        };
        // a burst inside the window is folded into the deadline
        assert_eq!(schedule.trigger(id), Trigger::Coalesced);
        assert_eq!(schedule.trigger(id), Trigger::Coalesced);
        assert_eq!(schedule.settle(id, generation), Settlement::Rerun);
        // the re-run arms a new deadline...
        let Trigger::Check(next) = schedule.trigger(id) else {
            panic!("the folded trigger checks at once");
        };
        assert!(next > generation);
        // ...and the old one is stale by then
        assert_eq!(schedule.settle(id, generation), Settlement::Stale);
        assert_eq!(schedule.settle(id, next), Settlement::Idle);
    }

    #[test]
    fn a_quiet_window_ends_idle() {
        let schedule = DetectSchedule::default();
        let id = tab();
        let Trigger::Check(generation) = schedule.trigger(id) else {
            panic!("check");
        };
        assert_eq!(schedule.settle(id, generation), Settlement::Idle);
        // the next trigger checks at once again
        assert!(matches!(schedule.trigger(id), Trigger::Check(_)));
    }

    #[test]
    fn tabs_are_scheduled_independently() {
        let schedule = DetectSchedule::default();
        let first = tab();
        let second = tab();
        let Trigger::Check(first_generation) = schedule.trigger(first) else {
            panic!("check");
        };
        let Trigger::Check(second_generation) = schedule.trigger(second) else {
            panic!("check");
        };
        // settling the second tab leaves the first one armed
        assert_eq!(schedule.settle(second, second_generation), Settlement::Idle);
        assert_eq!(schedule.trigger(first), Trigger::Coalesced);
        assert_eq!(schedule.settle(first, first_generation), Settlement::Rerun);
    }

    #[test]
    fn forgetting_a_tab_makes_its_deadline_stale() {
        let schedule = DetectSchedule::default();
        let id = tab();
        let Trigger::Check(generation) = schedule.trigger(id) else {
            panic!("check");
        };
        schedule.trigger(id);
        schedule.forget(id);
        assert_eq!(schedule.settle(id, generation), Settlement::Stale);
        // and it checks at once again afterwards
        assert!(matches!(schedule.trigger(id), Trigger::Check(_)));
        // switching detection off forgets every deadline
        let other = tab();
        let Trigger::Check(after) = schedule.trigger(other) else {
            panic!("check");
        };
        schedule.clear();
        assert_eq!(schedule.settle(other, after), Settlement::Stale);
        assert_eq!(schedule.settle(id, generation), Settlement::Stale);
    }
}
