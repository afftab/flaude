//! Auto-detected agents (SPEC §3.10): the controller side of `crate::agent_detect`.
//!
//! Every trigger (a title change, a finished command, a prompt mark, tab activation,
//! surface creation) goes through [`Controller::detect_trigger`], which coalesces per tab.
//! A check reads the tab's foreground process and classifies it; a detected agent gets an
//! exit watcher, and its kind is published through `sync_agent_display`, the same path hooks
//! use, so the row, the window title and `flaude-ctl tab list` stay in step. No polling.

use super::Controller;
use super::platform::defer_after;
use super::signals::exit_ends_session;
use super::with_controller;
use crate::agent_detect::process;
use crate::agent_detect::{self, DetectedAgent, ExitWatcher, INTERVAL, Settlement, Trigger};
use crate::tabs::TabId;
use dispatch2::DispatchQueue;
use flaude_proto::AgentKind;
use std::rc::Rc;

/// What `pid` runs, if it is a known agent (SPEC §3.10.2). Any failure means "no agent".
fn agent_process(pid: i32) -> Option<(AgentKind, i32)> {
    let info = process::describe(pid)?;
    agent_detect::classify(&info.exe, &info.invoked, &info.argv).map(|kind| (kind, pid))
}

impl Controller {
    /// A detection trigger for `id` (SPEC §3.10.2): checks at once unless a check for this
    /// tab ran less than [`INTERVAL`] ago; then it runs when that deadline fires.
    pub fn detect_trigger(self: &Rc<Self>, id: TabId) {
        if !self.settings().config.sidebar.detect_agents {
            return;
        }
        match self.detect_schedule.trigger(id) {
            Trigger::Check(generation) => {
                self.detect_check(id);
                self.detect_arm(id, generation);
            }
            Trigger::Coalesced => {}
        }
    }

    /// The one-shot deadline that ends the tab's coalescing window.
    fn detect_arm(&self, id: TabId, generation: u64) {
        defer_after(INTERVAL, move || {
            with_controller(|controller| controller.detect_deadline(id, generation));
        });
    }

    fn detect_deadline(self: &Rc<Self>, id: TabId, generation: u64) {
        if self.detect_schedule.settle(id, generation) == Settlement::Rerun {
            self.detect_trigger(id);
        }
    }

    /// Read the tab's foreground process and classify it (SPEC §3.10.2).
    fn detect_check(&self, id: TabId) {
        let surface = self.runtime(id).and_then(|runtime| runtime.handle());
        let found = surface
            .and_then(|surface| surface.foreground_pid())
            .and_then(agent_process);
        self.detect_apply(id, found);
    }

    /// Apply what a check found: an identical result changes nothing; a new agent gets an
    /// exit watcher; a vanished one takes its terminal title with it (SPEC §3.10.1).
    fn detect_apply(&self, id: TabId, found: Option<(AgentKind, i32)>) {
        // Same process as before, and its exit will be reported: nothing to do. A detection
        // whose watcher could not be created gets another chance at every check.
        let unchanged = self.detector.identity(id) == found;
        if unchanged && (found.is_none() || self.detector.is_watched(id)) {
            return;
        }
        let previous = match found {
            Some((kind, pid)) => self.detector.set(id, self.detect_watch(id, kind, pid)),
            None => self.detector.remove(id),
        };
        drop(previous);
        if found.is_none() {
            self.store.update(|store| store.forget_terminal_title(id));
        }
        self.sync_agent_display(id);
    }

    /// A detection with its exit watcher: when `pid` exits, the main thread clears the
    /// detection and looks at the tab again (the shell is usually the foreground by then).
    fn detect_watch(&self, id: TabId, kind: AgentKind, pid: i32) -> DetectedAgent {
        let watcher = ExitWatcher::new(pid, move || {
            DispatchQueue::main().exec_async(move || {
                with_controller(|controller| controller.detect_exited(id, pid));
            });
        });
        DetectedAgent::new(kind, pid, watcher)
    }

    /// The detected agent process exited (main queue, posted by the exit watcher). Only the
    /// process still recorded for the tab counts; an older watcher's event is ignored.
    /// Without a `SessionEnd` hook (kill -9, a crash) the tab's hook-derived Working /
    /// NeedsInput state and its sub-agent rows would stick forever, and the process that
    /// would ever clear them is gone, so the hook session ends here (SPEC §3.10.1). A newer
    /// agent detected in the meantime keeps its state: the stale exit is not its exit.
    fn detect_exited(self: &Rc<Self>, id: TabId, pid: i32) {
        let recorded = self.detector.identity(id).map(|(_, watched)| watched);
        if !exit_ends_session(recorded, pid) {
            return;
        }
        self.detect_apply(id, None);
        self.reset_hook_state(id);
        self.detect_trigger(id);
    }

    /// The tab is gone or its process tree was replaced: forget its detection.
    pub(crate) fn detect_forget(&self, id: TabId) {
        self.detect_schedule.forget(id);
        let previous = self.detector.remove(id);
        drop(previous);
    }

    /// `sidebar.detect_agents` was switched off (SPEC §3.10.5): forget every detection;
    /// hooks keep working.
    pub(crate) fn detect_disable_all(&self) {
        self.detect_schedule.clear();
        let previous = self.detector.clear();
        for (id, _) in &previous {
            self.store.update(|store| store.forget_terminal_title(*id));
            self.sync_agent_display(*id);
        }
        drop(previous);
    }

    /// `sidebar.detect_agents` was switched on: look at every tab once.
    pub(crate) fn detect_enable_all(self: &Rc<Self>) {
        let ids: Vec<TabId> = self
            .store
            .read(|store| store.tabs().iter().map(|tab| tab.id).collect());
        for id in ids {
            self.detect_trigger(id);
        }
    }
}
