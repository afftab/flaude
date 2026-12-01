//! Per-tab status signals (SPEC §7.3–7.4, §7.7, §3.9.3).
//!
//! Each tab owns a [`Signals`] record plus the agent-hook state machine from `flaude_proto`.
//! Every input (hook event, bell, progress, notification, activation, debounce deadline) updates
//! the record and then goes through one place: `refresh_status` merges the signals with
//! [`status::merge`] and writes the result with the store's `set_status`, which emits the typed
//! change event the sidebar and Dock badge follow. The agent phase both use is the one the
//! sidebar shows (`shown_phase`): the hook phase, or with `sidebar.title_status` on and no hook
//! session, the hint read from the terminal title (SPEC §3.13.1). The Working→Done debounce and
//! the removal of finished sub-agents are one-shot deadlines per tab; nothing polls.

use super::platform::defer_after;
use super::{Controller, with_controller};
use crate::agent_detect::merge_kind;
use crate::agent_detect::title;
use crate::notify::{NotificationKind, should_notify};
#[cfg(debug_assertions)]
use crate::status::TabStatus;
use crate::status::{self, Signals};
use crate::tabs::{AgentInfo, SubAgentInfo, TabId};
use flaude_proto::SessionInfoParams;
use flaude_proto::status::{reduce, session_info, tick};
use flaude_proto::{AgentEvent, AgentKind, AgentPhase, AgentState};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// Everything tracked for one tab.
#[derive(Default)]
struct TabSignals {
    agent: AgentState,
    marks: Signals,
    /// Bumped whenever the pending debounce changes; an older deadline then does nothing.
    deadline_generation: u64,
    /// A hook event arrived and no `SessionEnd` since: hook data is authoritative, so the
    /// title hint of SPEC §3.13 stays off for this tab. The status line alone does not
    /// set it.
    hook_session: bool,
}

#[derive(Default)]
pub struct StatusTracker {
    tabs: RefCell<HashMap<TabId, TabSignals>>,
}

impl StatusTracker {
    pub fn remove(&self, id: TabId) {
        self.tabs.borrow_mut().remove(&id);
    }

    /// Apply one hook event to the tab's state through the reducer. `viewing` is whether
    /// the user is looking at the tab (the tab is active AND the app is frontmost,
    /// SPEC §7.7.2): a turn end ends `Idle` when viewed, `Done` (and notifies) when not.
    /// Returns the phases before and after, and the next deadline, for the caller to act on.
    pub fn apply_hook(
        &self,
        id: TabId,
        event: &AgentEvent,
        now: Instant,
        viewing: bool,
    ) -> (AgentPhase, AgentPhase, Option<Instant>) {
        let mut tabs = self.tabs.borrow_mut();
        let tab = tabs.entry(id).or_default();
        let before = tab.agent.phase;
        let state = std::mem::take(&mut tab.agent);
        tab.agent = reduce(state, event, now, viewing);
        tab.deadline_generation += 1;
        // `SessionEnd` reduces to the default state: the hook session is over.
        tab.hook_session = tab.agent.kind != AgentKind::Shell;
        (before, tab.agent.phase, tab.agent.next_deadline())
    }

    /// End the tab's hook session the way a `SessionEnd` does (SPEC §3.8.4): the agent
    /// state, its sub-agents and the hook session flag go; terminal marks stay. Returns
    /// whether anything changed.
    pub fn end_hook_session(&self, id: TabId) -> bool {
        let mut tabs = self.tabs.borrow_mut();
        let Some(tab) = tabs.get_mut(&id) else {
            return false;
        };
        if tab.agent == AgentState::default() && !tab.hook_session {
            return false;
        }
        tab.agent = AgentState::default();
        tab.hook_session = false;
        tab.deadline_generation += 1;
        true
    }
}

/// Whether the exit of `pid` ends the tab's hook session: only when the tab still records
/// the same process. A different pid means a newer agent was detected after this watcher
/// was armed, and the stale exit notification must not wipe that newer state.
pub fn exit_ends_session(recorded_pid: Option<i32>, pid: i32) -> bool {
    recorded_pid == Some(pid)
}

impl Controller {
    fn is_active(&self, id: TabId) -> bool {
        self.active_id() == Some(id)
    }

    /// The agent detected in the tab's foreground process (SPEC §3.10), `Shell` for none.
    fn detected_kind(&self, id: TabId) -> AgentKind {
        self.detector
            .identity(id)
            .map_or(AgentKind::Shell, |(kind, _)| kind)
    }

    /// Change one tab's signals, then re-derive its displayed status.
    fn update_signals(&self, id: TabId, change: impl FnOnce(&mut TabSignals)) {
        {
            let mut tabs = self.status.tabs.borrow_mut();
            change(tabs.entry(id).or_default());
        }
        self.refresh_status(id);
    }

    /// Copy what the sidebar shows about the tab's agent (and its sub-agents, SPEC §3.9.2)
    /// into the store (SPEC §3.8), then refresh the tab status from the same shown phase.
    /// The kind shown is the hook's while a hook session is active, else the detected one
    /// (SPEC §3.10.4); the phase comes from the hooks, or with `sidebar.title_status` on
    /// and no hook session, from the terminal title (SPEC §3.13.1). The store drops values
    /// that ended up identical, so this emits nothing when only timing state (the debounce,
    /// a child's removal deadline) moved.
    pub(crate) fn sync_agent_display(&self, id: TabId) {
        // A closed tab has nothing to display, and creating its signals here would
        // resurrect a tracker entry that nothing ever removes. A live tab without one
        // still gets its (detected) agent shown, hence the store rather than the tracker.
        if !self.store.read(|store| store.get(id).is_some()) {
            return;
        }
        let detected = self.detected_kind(id);
        let info = {
            let mut tabs = self.status.tabs.borrow_mut();
            let tab = tabs.entry(id).or_default();
            AgentInfo {
                kind: merge_kind(tab.agent.kind, detected),
                phase: self.shown_phase(id, tab, detected),
                session_title: tab.agent.session_title.clone(),
                last_tool: tab.agent.last_tool.clone(),
                awaiting: tab.agent.awaiting,
                subagents: tab.agent.subagents.iter().map(SubAgentInfo::from).collect(),
                background: tab.agent.background.clone(),
                transcript: tab.agent.transcript.clone(),
            }
        };
        self.store.update(|store| {
            store.set_agent(id, info);
        });
        // The status mark follows the shown phase, so both stay in step.
        self.refresh_status(id);
        // An open sub-agent panel follows its agent's state (heading, transcript path).
        if self.viewing_tab(id) {
            crate::controller::defer(|| with_controller(|controller| controller.refresh_viewer()));
        }
    }

    /// Re-derive every tab's agent display (a setting that feeds it changed).
    pub(crate) fn sync_all_agent_displays(&self) {
        let ids: Vec<TabId> = self
            .store
            .read(|store| store.tabs().iter().map(|tab| tab.id).collect());
        for id in ids {
            self.sync_agent_display(id);
        }
    }

    /// The phase the sidebar shows for the tab; the rule itself is
    /// [`title::shown_phase`] (hook data wins; `sidebar.title_status`, off by default, reads a
    /// detected agent's spinner from its raw terminal title, SPEC §3.13.1).
    fn shown_phase(&self, id: TabId, tab: &TabSignals, detected: AgentKind) -> AgentPhase {
        let raw_title = || {
            self.store
                .read(|store| store.get(id).map(|tab| tab.auto_title.clone()))
                .unwrap_or_default()
        };
        title::shown_phase(
            tab.hook_session,
            tab.agent.phase,
            self.settings().config.sidebar.title_status,
            detected,
            raw_title,
        )
    }

    /// Session info from the Claude status line (SPEC §3.11.4): the newest non-empty
    /// `session_name` becomes the agent title (a rename still wins, SPEC §3.8.1), and a
    /// tab that did not know its agent is a Claude tab from now on. The rule itself is
    /// [`session_info`]; identical values are dropped by the store.
    pub fn on_session_info(&self, id: TabId, params: &SessionInfoParams) {
        {
            let mut tabs = self.status.tabs.borrow_mut();
            session_info(&mut tabs.entry(id).or_default().agent, params);
        }
        self.sync_agent_display(id);
    }

    /// `status::merge` the tab's signals and publish the result. The agent phase that
    /// counts is the one the sidebar shows ([`shown_phase`]): the title hint of SPEC §3.13.1
    /// moves the status mark together with the subtitle.
    fn refresh_status(&self, id: TabId) {
        let detected = self.detected_kind(id);
        let input = {
            let tabs = self.status.tabs.borrow();
            tabs.get(&id).map(|tab| Signals {
                agent: self.shown_phase(id, tab, detected),
                ..tab.marks
            })
        };
        let Some(input) = input else { return };
        let shown = status::merge(&input, self.is_active(id));
        self.store.update(|store| store.set_status(id, shown));
    }

    // --- terminal signals ---------------------------------------------------------------

    /// BEL: only meaningful when the tab is not being looked at (SPEC §7.3.1).
    pub(crate) fn signal_bell(&self, id: TabId) {
        if !self.is_active(id) {
            self.update_signals(id, |tab| tab.marks.bell = true);
        }
    }

    /// OSC 9;4: progress active/cleared. A progress run that ends in a hidden tab counts as
    /// finished (SPEC §7.3.3).
    pub(crate) fn signal_progress(&self, id: TabId, active: bool) {
        let hidden = !self.is_active(id);
        self.update_signals(id, |tab| {
            let was_running = tab.marks.progress;
            tab.marks.progress = active;
            if was_running && !active && hidden {
                tab.marks.finished = true;
            }
        });
    }

    /// A shell command finished in a hidden tab (SPEC §7.3).
    pub(crate) fn signal_command_finished(&self, id: TabId) {
        if !self.is_active(id) {
            self.update_signals(id, |tab| tab.marks.finished = true);
        }
    }

    /// OSC 9/777 notification: the tab wants attention (SPEC §7.3.2).
    pub(crate) fn signal_notification(&self, id: TabId) {
        if !self.is_active(id) {
            self.update_signals(id, |tab| tab.marks.notified = true);
        }
    }

    /// The tab was activated: marks are seen, `Done` becomes `Idle` (SPEC §7.2.2).
    pub(crate) fn signals_on_activate(&self, id: TabId) {
        self.update_signals(id, |tab| {
            tab.marks = tab.marks.on_activate();
            let state = std::mem::take(&mut tab.agent);
            tab.agent = state.on_activate();
        });
        self.sync_agent_display(id);
    }

    /// The shell restarted: forget everything.
    pub(crate) fn reset_signals(&self, id: TabId) {
        self.update_signals(id, |tab| {
            tab.agent = AgentState::default();
            tab.marks = Signals::default();
            tab.deadline_generation += 1;
            tab.hook_session = false;
        });
        self.sync_agent_display(id);
    }

    /// The agent process that produced the tab's hook state is gone without a `SessionEnd`
    /// (killed, crashed, or its shell exited): end the hook session so Working / NeedsInput
    /// and the sub-agent rows do not stick forever. Nothing happens to a tab without hook
    /// state.
    pub(crate) fn reset_hook_state(&self, id: TabId) {
        if self.status.end_hook_session(id) {
            self.sync_agent_display(id);
        }
    }

    // --- agent hooks --------------------------------------------------------------------

    /// A hook event for `id` (SPEC §7.5): run the reducer, publish what the sidebar shows,
    /// notify on transitions, and schedule the next deadline if one is pending (the
    /// Working→Done debounce or a finished sub-agent's removal).
    pub fn on_agent_event(self: &Rc<Self>, id: TabId, event: &AgentEvent) {
        crate::title_log::log_event(event);
        // "Viewing" for the turn-end target (SPEC §7.7.2): the tab is active AND the app
        // is frontmost. A finished turn on the active tab while the user is in another
        // app still ends `Done`, so the Finished notification fires.
        let viewing = self.is_active(id) && self.app_active.get();
        let (before, after, deadline) = self.status.apply_hook(id, event, Instant::now(), viewing);
        self.sync_agent_display(id);
        self.notify_phase_change(id, before, after);
        if let Some(deadline) = deadline {
            self.schedule_deadline(id, deadline);
        }
    }

    /// One-shot timer for the tab's next deadline (never repeating).
    fn schedule_deadline(self: &Rc<Self>, id: TabId, deadline: Instant) {
        let generation = {
            let tabs = self.status.tabs.borrow();
            tabs.get(&id).map_or(0, |tab| tab.deadline_generation)
        };
        let delay = deadline.saturating_duration_since(Instant::now());
        defer_after(delay, move || {
            with_controller(|controller| controller.deadline_fired(id, generation));
        });
    }

    /// The scheduled deadline arrived. Resolves the pending phase transition and removes
    /// finished sub-agents whose linger time is up; if another deadline is still pending
    /// (a later child, or the debounce), it is scheduled here.
    fn deadline_fired(self: &Rc<Self>, id: TabId, generation: u64) {
        let (before, after, next) = {
            let mut tabs = self.status.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(&id) else { return };
            if tab.deadline_generation != generation {
                return;
            }
            let before = tab.agent.phase;
            let state = std::mem::take(&mut tab.agent);
            tab.agent = tick(state, Instant::now());
            (before, tab.agent.phase, tab.agent.next_deadline())
        };
        self.sync_agent_display(id);
        self.notify_phase_change(id, before, after);
        if let Some(deadline) = next {
            self.schedule_deadline(id, deadline);
        }
    }

    /// Post a desktop notification when an agent starts waiting for the user or finishes
    /// (SPEC §7.7.2): only if the user is not already looking at that tab.
    fn notify_phase_change(&self, id: TabId, before: AgentPhase, after: AgentPhase) {
        if before == after {
            return;
        }
        let (kind, body) = match after {
            AgentPhase::NeedsInput => (NotificationKind::NeedsInput, "Waiting for your input"),
            AgentPhase::Done => (NotificationKind::Finished, "Finished"),
            _ => return,
        };
        let title = self
            .store
            .read(|store| store.get(id).map(|tab| tab.title().to_string()))
            .unwrap_or_default();
        self.post_notification(id, Some(kind), &title, body);
    }

    /// Post one notification for `id` if the rule in [`should_notify`] says so (SPEC §7.3.2,
    /// §7.7.2): the app is not frontmost or the tab is not the active one, and notifications
    /// are enabled. Debug builds record every posted notification so the input driver can
    /// assert on it (`expect-notify`) without a real system notification.
    pub(crate) fn post_notification(
        &self,
        id: TabId,
        kind: Option<NotificationKind>,
        title: &str,
        body: &str,
    ) {
        let settings = self.settings();
        let wanted = should_notify(
            self.app_active.get(),
            self.is_active(id),
            kind,
            &settings.config.notifications,
        );
        if !wanted {
            return;
        }
        #[cfg(debug_assertions)]
        self.debug_notifications
            .borrow_mut()
            .push(format!("{kind:?}\t{id}\t{title}\t{body}"));
        let sound = settings.config.notifications.sound;
        self.notifier.post(id, title, body, sound);
    }

    /// The terminal view gained focus: a bell is considered seen.
    pub(crate) fn signals_seen(&self, id: TabId) {
        let has_bell = {
            let tabs = self.status.tabs.borrow();
            tabs.get(&id).is_some_and(|tab| tab.marks.bell)
        };
        if has_bell {
            self.update_signals(id, |tab| tab.marks.bell = false);
        }
    }

    /// Debug aid: show `shown` on a tab by setting the signal that produces it.
    #[cfg(debug_assertions)]
    pub fn debug_set_status(&self, id: TabId, shown: TabStatus) {
        self.update_signals(id, |tab| {
            tab.marks = Signals::default();
            tab.agent = match shown {
                TabStatus::Working => AgentState::new(AgentPhase::Working),
                TabStatus::NeedsInput => AgentState::new(AgentPhase::NeedsInput),
                TabStatus::Done => AgentState::new(AgentPhase::Done),
                TabStatus::Idle | TabStatus::Bell => AgentState::default(),
            };
            tab.marks.bell = shown == TabStatus::Bell;
            // The debug phase is authoritative like hook data, whatever the title says.
            tab.hook_session = true;
        });
        self.sync_agent_display(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flaude_proto::BackgroundTask;

    fn hook(name: &str) -> AgentEvent {
        AgentEvent {
            tab_id: "t".into(),
            agent: "claude".into(),
            event: name.into(),
            session_id: None,
            session_title: None,
            tool_name: Some("Edit".into()),
            notification_type: None,
            agent_id: None,
            agent_type: None,
            background: Vec::new(),
            crons: None,
            is_interrupt: None,
            source: None,
            transcript_path: None,
            agent_transcript_path: None,
            payload: Default::default(),
        }
    }

    fn listed(event: &mut AgentEvent, kind: &str) {
        event.background = vec![BackgroundTask {
            kind: kind.into(),
            agent_type: Some("Explore".into()),
        }];
    }

    /// The real order of a detected agent that is killed (SPEC §3.10.2): the exit watcher
    /// is armed at the detection, the live session's hook events arrive AFTER it, and only
    /// then the process exits without a `SessionEnd`.
    fn detected_then_working() -> (StatusTracker, TabId) {
        let tracker = StatusTracker::default();
        let id = TabId(uuid::Uuid::new_v4());
        tracker.apply_hook(id, &hook("SessionStart"), Instant::now(), false);
        tracker.apply_hook(id, &hook("PreToolUse"), Instant::now(), false);
        (tracker, id)
    }

    #[test]
    fn an_exit_of_the_recorded_pid_ends_the_session_after_any_number_of_hooks() {
        let (tracker, id) = detected_then_working();
        assert_eq!(tracker.tabs.borrow()[&id].agent.phase, AgentPhase::Working);
        // the watcher fires and the tab still records the same process
        assert!(exit_ends_session(Some(4242), 4242));
        assert!(tracker.end_hook_session(id));
        let tab = &tracker.tabs.borrow()[&id];
        assert_eq!(tab.agent, AgentState::default());
        assert!(!tab.hook_session);
        // NeedsInput sticks the same way and ends the same way
        let (tracker, id) = detected_then_working();
        tracker.apply_hook(id, &hook("Notification"), Instant::now(), false);
        assert!(exit_ends_session(Some(4242), 4242));
        assert!(tracker.end_hook_session(id));
        assert_eq!(tracker.tabs.borrow()[&id].agent.phase, AgentPhase::Idle);
    }

    #[test]
    fn the_exit_decision_is_the_pid_not_the_hook_history() {
        // a `Stop` after the detection does not make the exit stale: the process that
        // produced the hook state is gone either way, so its state ends (the debounce to
        // `Done` would outlive a killed agent otherwise)
        let (tracker, id) = detected_then_working();
        tracker.apply_hook(id, &hook("Stop"), Instant::now(), false);
        assert!(exit_ends_session(Some(4242), 4242));
        // a different pid is a newer agent: its state must survive the old watcher
        assert!(!exit_ends_session(Some(4243), 4242));
        assert!(!exit_ends_session(None, 4242));
    }

    #[test]
    fn the_late_exit_of_a_replaced_agent_spares_the_newer_state() {
        let (tracker, id) = detected_then_working();
        // a newer agent is detected before the old watcher fires: the tab now records it
        let newer = Some(4243);
        tracker.apply_hook(id, &hook("Notification"), Instant::now(), false);
        assert_eq!(
            tracker.tabs.borrow()[&id].agent.phase,
            AgentPhase::NeedsInput
        );
        // the OLD process's exit notification arrives late: ignored
        assert!(!exit_ends_session(newer, 4242));
        assert_eq!(
            tracker.tabs.borrow()[&id].agent.phase,
            AgentPhase::NeedsInput
        );
        // the newer agent's own exit still ends the session
        assert!(exit_ends_session(newer, 4243));
        assert!(tracker.end_hook_session(id));
        assert_eq!(tracker.tabs.borrow()[&id].agent.phase, AgentPhase::Idle);
    }

    #[test]
    fn an_agent_exit_clears_the_sub_agents() {
        let (tracker, id) = detected_then_working();
        let mut start = hook("SubagentStart");
        start.agent_id = Some("a1".into());
        start.agent_type = Some("Explore".into());
        tracker.apply_hook(id, &start, Instant::now(), false);
        let mut stop = hook("Stop");
        listed(&mut stop, "subagent");
        tracker.apply_hook(id, &stop, Instant::now(), false);
        assert!(exit_ends_session(Some(4242), 4242));
        assert!(tracker.end_hook_session(id));
        let tab = &tracker.tabs.borrow()[&id];
        assert!(tab.agent.subagents.is_empty());
        assert!(tab.agent.background.is_empty());
        assert_eq!(tab.agent.phase, AgentPhase::Idle);
    }

    #[test]
    fn ending_a_session_without_hook_state_changes_nothing() {
        let tracker = StatusTracker::default();
        let id = TabId(uuid::Uuid::new_v4());
        assert!(!tracker.end_hook_session(id));
        assert!(
            !tracker.tabs.borrow().contains_key(&id),
            "no entry is created"
        );
        // terminal marks are not hook state and stay
        tracker.tabs.borrow_mut().insert(id, TabSignals::default());
        tracker.tabs.borrow_mut().get_mut(&id).unwrap().marks.bell = true;
        assert!(!tracker.end_hook_session(id));
        assert!(tracker.tabs.borrow()[&id].marks.bell);
    }
}
