//! Per-tab record of what was detected: the agent kind, its process, and the exit watcher
//! that outlives the detection. Main-thread only; the watcher is the only piece that talks
//! to other threads, and only through GCD.

use super::exit_watch::ExitWatcher;
use crate::tabs::TabId;
use flaude_proto::AgentKind;
use std::cell::RefCell;
use std::collections::HashMap;

/// An agent detected in one tab.
pub struct DetectedAgent {
    pub kind: AgentKind,
    pub pid: i32,
    /// Reports the process exit when it could be set up; cancelling it (by dropping) is
    /// part of every change.
    watcher: Option<ExitWatcher>,
}

impl DetectedAgent {
    /// A detection of `kind` in process `pid`; `watcher` reports its exit when it could be
    /// set up.
    pub fn new(kind: AgentKind, pid: i32, watcher: Option<ExitWatcher>) -> DetectedAgent {
        DetectedAgent { kind, pid, watcher }
    }

    pub fn identity(&self) -> (AgentKind, i32) {
        (self.kind, self.pid)
    }

    /// Whether the process exit will be reported for this detection.
    pub fn is_watched(&self) -> bool {
        self.watcher.is_some()
    }
}

#[derive(Default)]
pub struct Detector {
    tabs: RefCell<HashMap<TabId, DetectedAgent>>,
}

impl Detector {
    /// What is currently detected in `id`.
    pub fn identity(&self, id: TabId) -> Option<(AgentKind, i32)> {
        self.tabs.borrow().get(&id).map(DetectedAgent::identity)
    }

    /// Whether `id` has a detection whose exit watcher is in place.
    pub fn is_watched(&self, id: TabId) -> bool {
        self.tabs
            .borrow()
            .get(&id)
            .is_some_and(DetectedAgent::is_watched)
    }

    /// Record a detection and return the previous one, if any, so its watcher is dropped.
    pub fn set(&self, id: TabId, detected: DetectedAgent) -> Option<DetectedAgent> {
        self.tabs.borrow_mut().insert(id, detected)
    }

    /// Forget the detection of `id`, returning it so its watcher is dropped.
    pub fn remove(&self, id: TabId) -> Option<DetectedAgent> {
        self.tabs.borrow_mut().remove(&id)
    }

    /// Forget every detection (the setting was switched off), by tab; the watchers go with
    /// them.
    pub fn clear(&self) -> Vec<(TabId, DetectedAgent)> {
        self.tabs.borrow_mut().drain().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(pid: i32) -> DetectedAgent {
        let watcher = ExitWatcher::new(std::process::id() as i32, || {}).expect("watcher");
        DetectedAgent::new(AgentKind::Claude, pid, Some(watcher))
    }

    #[test]
    fn identities_follow_set_remove_and_clear() {
        let detector = Detector::default();
        let id = TabId(uuid::Uuid::new_v4());
        assert_eq!(detector.identity(id), None);
        assert!(detector.set(id, detected(1)).is_none());
        assert_eq!(detector.identity(id), Some((AgentKind::Claude, 1)));
        assert!(detector.is_watched(id));
        let previous = detector.set(id, detected(2)).expect("previous detection");
        assert_eq!(previous.identity(), (AgentKind::Claude, 1));
        assert_eq!(detector.remove(id).map(|d| d.pid), Some(2));
        assert_eq!(detector.identity(id), None);
        let other = TabId(uuid::Uuid::new_v4());
        detector.set(other, detected(3));
        assert_eq!(detector.clear().len(), 1);
        assert_eq!(detector.identity(other), None);
    }
}
