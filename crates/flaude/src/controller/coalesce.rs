//! Coalescing of high-frequency per-tab updates (SPEC §7.1.3e).
//!
//! Programs such as Claude Code update their title many times a second. Updates are queued
//! per tab (latest value wins), identical values are dropped up front, and everything is
//! applied once per 100 ms window with a single one-shot deferred call.

use super::Controller;
use super::platform::{defer_after, parse_pwd};
use crate::tabs::TabId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const FLUSH_DELAY: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Pending {
    title: Option<String>,
    cwd: Option<PathBuf>,
}

#[derive(Default)]
pub struct PendingUpdates {
    entries: RefCell<HashMap<TabId, Pending>>,
    scheduled: Cell<bool>,
}

impl PendingUpdates {
    /// Forget a queued directory for `id`, so a synchronous read cannot be undone by an
    /// older value still waiting for the next flush.
    pub(crate) fn forget_cwd(&self, id: TabId) {
        if let Some(pending) = self.entries.borrow_mut().get_mut(&id) {
            pending.cwd = None;
        }
    }

    /// Drop everything queued for `id` (the tab closed): a title or directory arriving
    /// after the flush would otherwise be applied to a tab that no longer exists.
    pub(crate) fn forget(&self, id: TabId) {
        self.entries.borrow_mut().remove(&id);
    }
}

impl Controller {
    /// Queue a new auto title for `id` unless it equals the current one. Every raw change
    /// is offered to the calibration log (SPEC §3.13.2), which writes only when
    /// `FLAUDE_LOG_TITLES` is set.
    pub fn queue_title(self: &Rc<Self>, id: TabId, title: String) {
        crate::title_log::log(&id, &title);
        // Hot path (agents retitle many times a second): compare against the stored title
        // by reference inside the read; no allocation for the unchanged common case.
        let unchanged = self
            .store
            .read(|store| store.get(id).is_some_and(|tab| tab.auto_title == title));
        let has_pending = self.has_pending_title(id);
        if unchanged && !has_pending {
            return;
        }
        let mut entries = self.pending.entries.borrow_mut();
        entries.entry(id).or_default().title = Some(title);
        drop(entries);
        self.schedule_flush();
    }

    /// Queue a raw `PWD` value (OSC 7) for `id` unless it is unchanged.
    pub fn queue_pwd(self: &Rc<Self>, id: TabId, raw: &str) {
        self.queue_cwd(id, parse_pwd(raw));
    }

    /// Queue a working directory read from the tab's foreground process (the `PWD` action
    /// never arrives from libghostty's embedded runtime). Identical values are dropped
    /// before they reach the store, and everything is applied at most once per 100 ms
    /// (SPEC §7.1.3e).
    pub fn queue_cwd(self: &Rc<Self>, id: TabId, cwd: PathBuf) {
        let current = self
            .store
            .read(|store| store.get(id).map(|tab| tab.cwd.clone()));
        let unchanged = current.as_ref() == Some(&cwd);
        if unchanged && !self.has_pending_cwd(id) {
            return;
        }
        let mut entries = self.pending.entries.borrow_mut();
        entries.entry(id).or_default().cwd = Some(cwd);
        drop(entries);
        self.schedule_flush();
    }

    fn has_pending_title(&self, id: TabId) -> bool {
        let entries = self.pending.entries.borrow();
        entries
            .get(&id)
            .is_some_and(|pending| pending.title.is_some())
    }

    fn has_pending_cwd(&self, id: TabId) -> bool {
        let entries = self.pending.entries.borrow();
        entries
            .get(&id)
            .is_some_and(|pending| pending.cwd.is_some())
    }

    fn schedule_flush(self: &Rc<Self>) {
        if self.pending.scheduled.replace(true) {
            return;
        }
        let controller = self.clone();
        defer_after(FLUSH_DELAY, move || controller.flush_pending());
    }

    /// Apply every queued update; the store drops values that ended up identical.
    pub(crate) fn flush_pending(&self) {
        self.pending.scheduled.set(false);
        let drained = std::mem::take(&mut *self.pending.entries.borrow_mut());
        for (id, pending) in drained {
            self.apply_pending(id, pending);
        }
    }

    fn apply_pending(&self, id: TabId, pending: Pending) {
        let Pending { title, cwd } = pending;
        let had_title = title.is_some();
        self.store.update(|store| {
            if let Some(title) = title {
                store.set_auto_title(id, &title);
            }
            if let Some(cwd) = cwd {
                store.set_cwd(id, cwd);
            }
        });
        // The title hint (SPEC §3.13.1) reads the stored title: re-derive mark and status.
        if had_title && self.settings().config.sidebar.title_status {
            self.sync_agent_display(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PendingUpdates;
    use crate::tabs::TabId;
    use std::path::PathBuf;

    #[test]
    fn a_closed_tab_drops_its_queued_updates() {
        let pending = PendingUpdates::default();
        let (a, b) = (TabId::new(), TabId::new());
        {
            let mut entries = pending.entries.borrow_mut();
            entries.entry(a).or_default().title = Some("stale".into());
            entries.entry(b).or_default().cwd = Some(PathBuf::from("/tmp"));
        }
        pending.forget(a);
        let entries = pending.entries.borrow();
        assert!(
            !entries.contains_key(&a),
            "nothing may be applied to a closed tab"
        );
        assert!(entries.get(&b).is_some_and(|pending| pending.cwd.is_some()));
        // forgetting the cwd alone keeps the title
        drop(entries);
        pending.entries.borrow_mut().entry(b).or_default().title = Some("t".into());
        pending.forget_cwd(b);
        let entries = pending.entries.borrow();
        assert!(
            entries
                .get(&b)
                .is_some_and(|pending| pending.cwd.is_none() && pending.title.is_some())
        );
    }
}
