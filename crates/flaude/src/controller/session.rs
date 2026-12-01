//! Saving and restoring the session (SPEC §8.1): tabs, active tab, window frame, sidebar.
//!
//! Saves are triggered by store changes and window moves/resizes, debounced with a one-shot
//! deferred call (no polling), skipped when nothing changed, and always done once more on quit.

use super::Controller;
use super::platform::{defer_after, home_dir};
use crate::instance::Role;
use crate::persist::{self, SavedTab, State, WindowState};
use crate::tabs::{Fields, StoreChange, TabId};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Quiet period after the last change before the state is written (SPEC §8.1.1).
const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);
/// A burst of changes is written at the latest this long after its first unsaved change
/// (SPEC §8.1.1): a busy agent can otherwise keep pushing the write back for minutes.
const SAVE_MAX_WAIT: Duration = Duration::from_secs(5);

/// Whether a store change touches saved state (SPEC §8.1): structure, activation and the
/// fields `state.json` records. Status, agent, sub-agent and exit changes never reach the
/// file, so they must not keep delaying the write of a real change.
pub fn change_persists(change: &StoreChange) -> bool {
    match change {
        StoreChange::Inserted(_) | StoreChange::Removed(_) | StoreChange::Moved { .. } => true,
        StoreChange::Activated { .. } => true,
        StoreChange::Updated(_, fields) => fields
            .intersects(Fields::TITLE | Fields::CWD | Fields::PARENT | Fields::PIN | Fields::COLOR),
    }
}

/// The pure timing model of the save debounce: a trailing `SAVE_DEBOUNCE` after the newest
/// change, but at most `SAVE_MAX_WAIT` after the first unsaved one. Time is passed in, so
/// the model is testable without sleeping.
#[derive(Debug, Default, PartialEq)]
pub struct SaveBurst {
    /// When the first still-unsaved change of the current burst happened.
    first: Option<Instant>,
    /// The newest change's generation and when its deferred call may write.
    newest: Option<(u64, Instant)>,
    /// Counts changes over the whole run: a generation never repeats after a save.
    changes: u64,
}

impl SaveBurst {
    /// Record a change at `now`: the generation to check and how long to wait.
    pub fn touch(&mut self, now: Instant) -> (u64, Duration) {
        self.changes = self.changes.wrapping_add(1);
        let generation = self.changes;
        let first = *self.first.get_or_insert(now);
        let elapsed = now.saturating_duration_since(first);
        let wait = SAVE_DEBOUNCE.min(SAVE_MAX_WAIT.saturating_sub(elapsed));
        self.newest = Some((generation, now + wait));
        (generation, wait)
    }

    /// Whether the deferred call of `generation` should write at `now`: its own wait is
    /// over, or the burst has reached the maximum wait. A superseded call only writes at
    /// the maximum wait, so the state cannot stay unsaved for ever.
    pub fn due(&self, generation: u64, now: Instant) -> bool {
        if self
            .first
            .is_some_and(|first| now.saturating_duration_since(first) >= SAVE_MAX_WAIT)
        {
            return true;
        }
        match self.newest {
            Some((newest, deadline)) => newest == generation && now >= deadline,
            None => false,
        }
    }

    /// The state was written: the burst is over.
    pub fn saved(&mut self) {
        self.first = None;
        self.newest = None;
    }
}

pub struct SessionState {
    dir: PathBuf,
    /// Only the owner writes `state.json` (SPEC §3.17.4).
    role: Role,
    burst: RefCell<SaveBurst>,
    last_saved: RefCell<Option<State>>,
}

impl SessionState {
    pub fn new(role: Role) -> SessionState {
        SessionState {
            dir: persist::state_dir(),
            role,
            burst: RefCell::new(SaveBurst::default()),
            last_saved: RefCell::new(None),
        }
    }

    #[cfg(test)]
    fn for_dir(dir: PathBuf, role: Role) -> SessionState {
        SessionState {
            dir,
            role,
            burst: RefCell::new(SaveBurst::default()),
            last_saved: RefCell::new(None),
        }
    }

    /// Whether this instance may write the session file.
    pub fn is_owner(&self) -> bool {
        self.role == Role::Owner
    }

    /// Write `state` unless it equals what was last written. A guest never writes
    /// (SPEC §3.17.4): its pins last only for its own run.
    pub fn save(&self, state: &State) {
        if !self.is_owner() {
            return;
        }
        if self.last_saved.borrow().as_ref() == Some(state) {
            return;
        }
        match persist::save_to(&self.dir, state) {
            Ok(()) => *self.last_saved.borrow_mut() = Some(state.clone()),
            Err(error) => tracing::warn!("could not save state: {error}"),
        }
    }
}

impl Controller {
    /// The current session as a serialisable snapshot.
    fn snapshot(&self) -> State {
        let (tabs, active) = self.store.read(|store| {
            let tabs: Vec<SavedTab> = store
                .tabs()
                .iter()
                .map(|tab| SavedTab {
                    id: tab.id.to_string(),
                    custom_title: tab.custom_title.clone(),
                    cwd: tab.cwd.to_string_lossy().into_owned(),
                    parent_id: tab.parent.map(|id| id.to_string()),
                    pinned: tab.pinned,
                    pin_cwd: tab
                        .pin_cwd
                        .as_deref()
                        .map(|path| path.to_string_lossy().into_owned()),
                    color: tab.color.explicit,
                })
                .collect();
            (tabs, store.active().map(|id| id.to_string()))
        });
        State {
            version: persist::STATE_VERSION,
            window: WindowState {
                config_width: Some(self.settings().config.sidebar.width),
                ..self.window.saved_state()
            },
            tabs,
            active_tab: active,
        }
    }

    /// Write the state now unless it equals what was last written (a guest writes nothing).
    /// Every tab's directory is read from its shell first, so the file records where each
    /// tab really is (SPEC §8.1).
    pub fn save_state_now(&self) {
        self.refresh_all_cwds();
        self.session.save(&self.snapshot());
        self.session.burst.borrow_mut().saved();
    }

    /// Save once changes have been quiet for `SAVE_DEBOUNCE`, and at the latest
    /// `SAVE_MAX_WAIT` after the first unsaved change (SPEC §8.1.1). Only changes that are
    /// persisted call this ([`change_persists`]).
    pub fn schedule_save(self: &Rc<Self>) {
        let (generation, wait) = self.session.burst.borrow_mut().touch(Instant::now());
        let controller = self.clone();
        defer_after(wait, move || {
            let due = controller
                .session
                .burst
                .borrow()
                .due(generation, Instant::now());
            if !due {
                return;
            }
            controller.save_state_now();
        });
    }

    /// Recreate the saved tabs with fresh shells, or open one default tab (SPEC §8.1.2,
    /// §3.17.5). Pinned tabs always come back; the rest only while `restore_tabs` is on.
    /// A pinned tab whose directory is missing starts in the fallback directory but keeps
    /// its bookmark, so the next save does not lose it.
    pub fn start_session(&self, state: Option<State>) {
        let restore = self.settings().config.general.restore_tabs;
        let plan = persist::restore_plan(state.as_ref(), restore, self.is_owner());
        let restored = plan.restore(&self.default_directory(), |path| path.is_dir());
        let mut active: Option<TabId> = None;
        for tab in restored {
            let spec = super::lifecycle::TabSpec {
                id: Some(TabId(tab.id)),
                cwd: Some(tab.cwd),
                custom_title: tab.custom_title,
                activate: false,
                // Only a parent that was restored too is kept (SPEC §3.9.5).
                parent: tab.parent_id.map(TabId),
                run: None,
                // A restored tab is no worker: job ids live in the jobs folder, not in the
                // session (SPEC §3.19.3).
                job: None,
                pinned: tab.pinned,
                pin_cwd: tab.pin_cwd,
                color: tab.color,
            };
            let opened = self.open_tab(spec);
            if tab.active {
                active = opened;
            }
        }
        let first = self
            .store
            .read(|store| store.tabs().first().map(|tab| tab.id));
        match active.or(first) {
            Some(id) => self.activate(id),
            None => {
                self.new_tab(None, true);
            }
        }
    }

    /// Whether this instance owns the session (SPEC §3.17.4).
    pub(crate) fn is_owner(&self) -> bool {
        self.session.is_owner()
    }

    /// `default_cwd` from the config, else `$HOME`.
    pub(crate) fn default_directory(&self) -> PathBuf {
        let wanted = self.settings().config.default_cwd();
        if wanted.is_dir() { wanted } else { home_dir() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("flaude-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn state() -> State {
        State {
            version: persist::STATE_VERSION,
            window: crate::persist::WindowState::default(),
            tabs: Vec::new(),
            active_tab: None,
        }
    }

    #[test]
    fn a_guest_never_writes_state_json() {
        let dir = temp_dir("guest");
        let session = SessionState::for_dir(dir.clone(), Role::Guest);
        assert!(!session.is_owner());
        session.save(&state());
        assert!(
            !dir.join("state.json").exists(),
            "a guest must leave the owner's file alone"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_persisted_changes_schedule_a_save() {
        let id = TabId::new();
        for change in [
            StoreChange::Inserted(0),
            StoreChange::Removed(0),
            StoreChange::Moved { from: 0, to: 1 },
            StoreChange::Activated {
                old: None,
                new: Some(id),
            },
            StoreChange::Updated(id, Fields::TITLE),
            StoreChange::Updated(id, Fields::CWD),
            StoreChange::Updated(id, Fields::PARENT),
            StoreChange::Updated(id, Fields::PIN),
            StoreChange::Updated(id, Fields::COLOR),
            // a field that goes with the file plus one that does not still persists
            StoreChange::Updated(id, Fields::STATUS | Fields::TITLE),
        ] {
            assert!(change_persists(&change), "{change:?} is saved state");
        }
        // A busy agent updates these far more often than the debounce; none is written.
        for fields in [
            Fields::STATUS,
            Fields::AGENT,
            Fields::CHILDREN,
            Fields::EXITED,
            Fields::STATUS | Fields::AGENT | Fields::CHILDREN | Fields::EXITED,
        ] {
            assert!(
                !change_persists(&StoreChange::Updated(id, fields)),
                "{fields:?} is not saved state"
            );
        }
    }

    #[test]
    fn a_quiet_burst_saves_after_the_debounce() {
        let mut burst = SaveBurst::default();
        let start = Instant::now();
        let (generation, wait) = burst.touch(start);
        assert_eq!(wait, SAVE_DEBOUNCE);
        // not yet, then yes
        assert!(!burst.due(generation, start + SAVE_DEBOUNCE / 2));
        assert!(burst.due(generation, start + SAVE_DEBOUNCE));
        // a write ends the burst: the next change starts a fresh debounce
        burst.saved();
        let (next, wait) = burst.touch(start + Duration::from_secs(60));
        assert_eq!(wait, SAVE_DEBOUNCE);
        assert_ne!(next, generation);
    }

    #[test]
    fn a_busy_burst_never_waits_longer_than_the_max_wait() {
        let mut burst = SaveBurst::default();
        let start = Instant::now();
        // a change every 100 ms for longer than the max wait: every call asks for at most
        // the time left before the deadline
        let mut newest = 0;
        for step in 0..60_u64 {
            let now = start + Duration::from_millis(step * 100);
            let (generation, wait) = burst.touch(now);
            newest = generation;
            let deadline = start + SAVE_MAX_WAIT;
            // the debounce, but never past the deadline of the first unsaved change
            let expected = SAVE_DEBOUNCE.min(deadline.saturating_duration_since(now));
            assert_eq!(wait, expected, "step {step}");
        }
        // the oldest generation's deferred call (waiting the debounce at the end) still
        // saves once the max wait has passed, so a busy tab cannot starve the file
        assert!(burst.due(1, start + SAVE_MAX_WAIT));
        // and the newest one saves as soon as its own shorter wait is over
        assert!(burst.due(newest, start + SAVE_MAX_WAIT));
        // while a newer change is still inside the max wait, the stale call does nothing
        let mut early = SaveBurst::default();
        let (stale, _) = early.touch(start);
        early.touch(start + Duration::from_millis(100));
        assert!(!early.due(stale, start + Duration::from_millis(600)));
    }

    #[test]
    fn an_owner_writes_state_json_once_per_change() {
        let dir = temp_dir("owner");
        let session = SessionState::for_dir(dir.clone(), Role::Owner);
        assert!(session.is_owner());
        session.save(&state());
        assert!(dir.join("state.json").exists());
        let before = std::fs::read(dir.join("state.json")).unwrap();
        // the same snapshot is not written again
        session.save(&state());
        assert_eq!(std::fs::read(dir.join("state.json")).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
