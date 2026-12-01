//! Tab lifecycle: create, close, restart, duplicate (SPEC §7.2).

use super::platform::{confirm_alert, home_dir};
use super::{Controller, TabRuntime, with_controller};
use crate::config::CloseLastTab;
use crate::ghostty::{Surface, SurfaceOptions};
use crate::tabs::{Tab, TabId};
use crate::terminal_view::TerminalView;
use objc2::rc::Retained;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The notice shown when a tab's surface could not be created (SPEC §4.3.4b): names the
/// directory that failed, and stays short enough for the one-line pill.
pub(crate) fn surface_error_notice(cwd: &Path) -> String {
    format!("Could not open a terminal in {}", cwd.display())
}

/// Automatic restarts (`general.on_exit = "restart"`) a tab gets within
/// [`RESTART_WINDOW`] before the exit banner takes over: a shell that dies at once (a bad
/// `$SHELL`) would otherwise restart in a tight loop for ever.
pub(crate) const MAX_AUTO_RESTARTS: usize = 5;
pub(crate) const RESTART_WINDOW: Duration = Duration::from_secs(5);

/// Counts one tab's automatic restarts inside the window. Pure: time is passed in.
#[derive(Debug, Default)]
pub struct RestartLimiter {
    restarts: VecDeque<Instant>,
}

impl RestartLimiter {
    /// Record an automatic restart at `now`; `false` once the limit is reached, when the
    /// exit banner should show instead (the user can still restart it by hand).
    pub fn allow(&mut self, now: Instant) -> bool {
        while let Some(first) = self.restarts.front()
            && now.saturating_duration_since(*first) > RESTART_WINDOW
        {
            self.restarts.pop_front();
        }
        if self.restarts.len() >= MAX_AUTO_RESTARTS {
            return false;
        }
        self.restarts.push_back(now);
        true
    }
}

/// Most tabs the app holds at once. Every surface costs memory and a file descriptor, so a
/// script flooding `tab.new` is refused once this many are open (SPEC §3.9.5, §7.5.3).
pub(crate) const MAX_TABS: usize = 100;

/// The exit state a restart leaves on a tab whose shell exited with `code`: a successful
/// swap clears it (a fresh shell runs); a failed surface creation keeps it, so the exit
/// banner (with the code) shows and ⏎ can retry the restart instead of leaving a dead
/// pane with no way back (SPEC §3.5.3, §4.3.4b).
pub(crate) fn restart_exit_state(created: bool, code: u32) -> Option<u32> {
    if created { None } else { Some(code) }
}

/// What Close Others closes: every tab except `keep` and the pinned ones. Pinned tabs are
/// the "always there when Flaude starts" bookmarks (SPEC §3.17); a bulk close must not
/// remove them with no way back.
pub(crate) fn close_others_targets(tabs: &[(TabId, bool)], keep: TabId) -> Vec<TabId> {
    let mut targets = Vec::new();
    for (id, pinned) in tabs {
        if *id != keep && !pinned {
            targets.push(*id);
        }
    }
    targets
}

/// What to open: a fresh tab, or a restored one with its saved id and title.
pub struct TabSpec {
    pub id: Option<TabId>,
    pub cwd: Option<PathBuf>,
    pub custom_title: Option<String>,
    pub activate: bool,
    /// The tab to nest under (SPEC §3.9.5); resolved to a top-level ancestor.
    pub parent: Option<TabId>,
    /// A command to type into the new shell and submit (SPEC §3.9.5).
    pub run: Option<String>,
    /// The worker job the tab runs (SPEC §3.19.6): parsed from a `run` text of
    /// `flaude-ctl run-job <id>`; `None` for every other tab.
    pub job: Option<u64>,
    /// Restore the tab as a pinned bookmark (SPEC §3.17.1).
    pub pinned: bool,
    /// The directory a restored pinned tab returns to.
    pub pin_cwd: Option<PathBuf>,
    /// The palette slot chosen in **Color ▸** (SPEC §3.16.2).
    pub color: Option<u8>,
}

impl Controller {
    /// Environment passed to a new shell (SPEC §7.2.1, §7.5.1, §3.9.5).
    fn tab_env(&self, id: TabId, parent: Option<TabId>) -> Vec<(String, String)> {
        super::spawn::shell_env(id, parent, &self.agent_env.borrow())
    }

    #[cfg(debug_assertions)]
    fn take_debug_command(&self) -> Option<String> {
        self.debug_command.take()
    }

    #[cfg(not(debug_assertions))]
    fn take_debug_command(&self) -> Option<String> {
        None
    }

    fn surface_options(
        &self,
        id: TabId,
        cwd: &Path,
        first: bool,
        parent: Option<TabId>,
        run: Option<&str>,
    ) -> SurfaceOptions {
        SurfaceOptions {
            cwd: Some(cwd.to_path_buf()),
            env: self.tab_env(id, parent),
            first,
            // Keep the pane after the shell exits so we can show the banner (SPEC §3.5.3).
            wait_after_command: true,
            scale: self.window.window.backingScaleFactor(),
            command: self.take_debug_command(),
            // `--run` is typed into the new shell as if the user typed it (SPEC §3.9.5).
            initial_input: run.map(flaude_proto::initial_input),
        }
    }

    fn new_view_and_surface(
        &self,
        id: TabId,
        cwd: &Path,
        first: bool,
        parent: Option<TabId>,
        run: Option<&str>,
    ) -> Option<(Retained<TerminalView>, Surface)> {
        let view = TerminalView::new(self.mtm, id, self.window.terminal_frame());
        self.window.add_terminal_view(&view);
        let options = self.surface_options(id, cwd, first, parent, run);
        let nsview = Retained::as_ptr(&view) as *mut std::os::raw::c_void;
        let Some(surface) = Surface::new(self.ghostty.raw(), nsview, id, &options) else {
            tracing::error!("ghostty_surface_new failed for tab {id}");
            view.removeFromSuperview();
            // No tab exists yet, so the error has no tab to live in: one notice, and the app
            // keeps running (SPEC §4.3.4b). Never panic across the FFI boundary.
            self.show_notice(&surface_error_notice(cwd));
            return None;
        };
        view.set_surface(Some(surface.handle()));
        // The scheme the app is actually running under (forced mode first), not the raw
        // system choice (SPEC §3.14.3): forced Light on a dark Mac must open light tabs.
        surface.set_color_scheme(self.effective_scheme());
        Some((view, surface))
    }

    /// The directory a new tab should start in: given, else the active tab's current
    /// directory (read from its shell first), else the configured `default_cwd` (falling
    /// back to `$HOME`).
    fn start_directory(&self, requested: Option<PathBuf>) -> PathBuf {
        if requested.is_none() {
            let active = self.store.read(|store| store.active());
            if let Some(active) = active {
                self.refresh_cwd_now(active);
            }
        }
        let inherited = self
            .store
            .read(|store| store.active_tab().map(|tab| tab.cwd.clone()));
        requested
            .or(inherited)
            .filter(|path| path.is_dir())
            .unwrap_or_else(|| self.default_directory())
    }

    /// Create a tab (SPEC §6.5). Returns `None` if libghostty could not create the surface.
    pub fn new_tab(&self, cwd: Option<PathBuf>, activate: bool) -> Option<TabId> {
        self.open_tab(TabSpec {
            id: None,
            cwd,
            custom_title: None,
            activate,
            parent: None,
            run: None,
            job: None,
            pinned: false,
            pin_cwd: None,
            color: None,
        })
    }

    /// Create a tab from a full spec (also used to restore saved tabs and to spawn one).
    /// Returns `None` for a restored id that is already live (a `state.json` listing it
    /// twice): the existing tab keeps its surface and nothing replaces it.
    pub fn open_tab(&self, spec: TabSpec) -> Option<TabId> {
        let id = spec.id.unwrap_or_default();
        if self.tab_is_live(id) {
            tracing::warn!("tab {id} is already open; not opening it again");
            return None;
        }
        let cwd = self.start_directory(spec.cwd);
        let parent = self.store.read(|store| store.resolve_parent(spec.parent));
        let first = self.runtimes.borrow().is_empty();
        let (view, surface) =
            self.new_view_and_surface(id, &cwd, first, parent, spec.run.as_deref())?;
        let runtime = Rc::new(TabRuntime::new(view, surface));
        self.runtimes.borrow_mut().insert(id, runtime);
        let mut tab = Tab::new(id, cwd);
        // A `--run` tab shows the command's name until the terminal reports a real title
        // (SPEC §3.9.5); an explicit `--title` still wins because it is applied below.
        if spec.custom_title.is_none()
            && let Some(run) = spec.run.as_deref()
        {
            tab.auto_title = super::spawn::run_title(run);
        }
        tab.pinned = spec.pinned;
        tab.pin_cwd = spec.pin_cwd;
        tab.color.explicit = spec.color;
        tab.job = spec.job;
        let added = self.store.update(|store| match parent {
            Some(parent) => store.add_with_parent(tab, Some(parent)),
            None => store.add(tab),
        });
        if added.is_none() {
            // The store refuses an id it already lists, which only happens when the store
            // and the runtimes disagree: the listed tab stays, the new surface goes.
            let runtime = self.runtimes.borrow_mut().remove(&id)?;
            runtime.view().set_surface(None);
            drop(runtime.surface.borrow_mut().take());
            runtime.view().removeFromSuperview();
            return None;
        }
        if let Some(title) = spec.custom_title {
            self.store.update(|store| store.rename(id, &title));
        }
        if spec.activate {
            self.activate(id);
        } else {
            self.hide_tab(id);
        }
        // A worker tab is probed the first time it is seen, so an already-finished job
        // shows its mark at once (SPEC §3.19.6), and the watcher covers its status file.
        if let Some(job) = spec.job {
            self.job_seen(id, job);
        }
        // Surface creation is a detection trigger (SPEC §3.10.2); the process starts after
        // the surface exists, so look once the current call stack has unwound.
        super::defer(move || with_controller(|controller| controller.detect_trigger(id)));
        Some(id)
    }

    /// Whether `id` belongs to a live tab: a runtime, or an entry in the store.
    fn tab_is_live(&self, id: TabId) -> bool {
        self.runtime(id).is_some() || self.store.read(|store| store.get(id).is_some())
    }

    /// Close without confirmation, then activate the MRU neighbour (SPEC §7.2.3).
    pub fn close_tab_now(&self, id: TabId) {
        // The surface is still live here: answer a clipboard request waiting for the user
        // now, BEFORE the runtime is removed — the deny resolves the surface through it,
        // so a later call would find nothing and libghostty's request state would leak
        // (SPEC §4.4).
        crate::ghostty::deny_pending_for(id);
        let runtime = self.runtimes.borrow_mut().remove(&id);
        self.detect_forget(id);
        self.status.remove(id);
        // Queued title/cwd updates and a secure-input request die with the tab.
        self.pending.forget(id);
        self.forget_secure_input(id);
        self.auto_restarts.borrow_mut().remove(&id);
        let next = self.store.update(|store| store.close(id));
        // A closed tab no longer needs input and keeps no delivered notification (SPEC
        // §7.7.4): the badge is otherwise recomputed on STATUS changes only.
        self.notifier.clear(id);
        self.update_dock_badge();
        // Frees the surface after the store no longer lists the tab.
        drop(runtime);
        if self.store.read(|store| store.is_empty()) {
            self.last_tab_closed();
        } else if let Some(next) = next {
            self.activate(next);
        }
    }

    /// SPEC §7.2.3: closing the last tab opens a fresh one, or closes the window (config).
    fn last_tab_closed(&self) {
        match self.settings().config.general.close_last_tab {
            CloseLastTab::NewTab => {
                self.new_tab(None, true);
            }
            CloseLastTab::CloseWindow => {
                self.skip_quit_confirm.set(true);
                self.window.window.close();
            }
        }
    }

    fn tab_needs_confirm(&self, id: TabId) -> bool {
        if !self.settings().config.general.confirm_close_busy {
            return false;
        }
        let has_exited = self
            .store
            .read(|store| store.get(id).is_some_and(|tab| tab.exited.is_some()));
        if has_exited {
            return false;
        }
        let surface = self.runtime(id).and_then(|runtime| runtime.handle());
        surface.is_some_and(|surface| surface.needs_confirm_quit())
    }

    /// Close with confirmation if a process is running.
    pub fn request_close_tab(&self, id: TabId) {
        if self.tab_needs_confirm(id) {
            let message =
                "A process is still running in this tab. Closing it will terminate the process.";
            if !confirm_alert(self.mtm, "Close this tab?", message, "Close") {
                return;
            }
        }
        self.close_tab_now(id);
    }

    /// Close the active tab (menu/shortcut path).
    pub fn close_active_tab(&self) {
        if let Some(id) = self.active_id() {
            self.request_close_tab(id);
        }
    }

    /// Close every tab except `keep` and the pinned bookmarks (SPEC §3.17.3) after one
    /// confirmation if any of the closable ones is busy.
    pub fn close_others(&self, keep: TabId) {
        let others: Vec<TabId> = self.store.read(|store| {
            let listed: Vec<(TabId, bool)> = store
                .tabs()
                .iter()
                .map(|tab| (tab.id, tab.pinned))
                .collect();
            close_others_targets(&listed, keep)
        });
        let any_busy = others.iter().any(|id| self.tab_needs_confirm(*id));
        if any_busy {
            let message = "Some tabs have running processes that will be terminated.";
            if !confirm_alert(self.mtm, "Close other tabs?", message, "Close") {
                return;
            }
        }
        for id in others {
            self.close_tab_now(id);
        }
        self.activate(keep);
    }

    pub(crate) fn close_right_of(&self, id: TabId) {
        let to_close: Vec<TabId> = self.store.read(|store| {
            // Everything after the tab's group, so a root's own children are not closed.
            let start = store.group_range(id).map_or(store.len(), |range| range.end);
            store.tabs().iter().skip(start).map(|tab| tab.id).collect()
        });
        for id in to_close {
            self.close_tab_now(id);
        }
    }

    /// Open a new tab in `id`'s working directory and activate it (SPEC §3.9.5).
    pub fn duplicate_tab(&self, id: TabId) {
        self.refresh_cwd_now(id);
        let cwd = self
            .store
            .read(|store| store.get(id).map(|tab| tab.cwd.clone()));
        self.new_tab(cwd, true);
    }

    /// Promote a spawned tab to top level, right after its former parent (SPEC §3.9.5).
    pub fn detach_tab(&self, id: TabId) {
        self.store.update(|store| store.detach(id));
    }

    /// Pin or unpin a tab (SPEC §3.17.3). Pinning stores the current directory as the place
    /// the tab returns to and detaches it from its parent; unpinning forgets the bookmark.
    pub fn set_pinned(&self, id: TabId, pinned: bool) {
        // The bookmark must be where the shell is now, not where it was at the last
        // trigger (SPEC §3.17.1).
        if pinned {
            self.refresh_cwd_now(id);
        }
        self.store.update(|store| {
            if pinned {
                store.pin(id);
            } else {
                store.unpin(id);
            }
        });
    }

    /// Whether tab `id` may restart itself once more (`on_exit = restart`); the limiter
    /// counts the automatic restarts of the last few seconds.
    pub(crate) fn auto_restart_allowed(&self, id: TabId) -> bool {
        self.auto_restarts
            .borrow_mut()
            .entry(id)
            .or_default()
            .allow(Instant::now())
    }

    /// ⌘⌥P and the menu item: flip the active tab (SPEC §3.17.3).
    pub fn toggle_pin_active(&self) {
        let Some(id) = self.active_id() else {
            return;
        };
        let pinned = self
            .store
            .read(|store| store.get(id).is_some_and(|tab| tab.pinned));
        self.set_pinned(id, !pinned);
    }

    /// Choose a palette slot, or `None` for Automatic (SPEC §3.16.2).
    pub fn set_tab_color(&self, id: TabId, slot: Option<u8>) {
        self.store.update(|store| store.set_color(id, slot));
    }

    /// Replace a dead surface with a fresh shell in the same tab (exit banner ⏎).
    /// `exit_code` is the code the dead shell exited with; a failed surface creation keeps
    /// it on the tab so the banner and the ⏎ restart path stay (SPEC §3.5.3).
    pub fn restart_tab(&self, id: TabId, exit_code: u32) {
        let Some(runtime) = self.runtime(id) else {
            return;
        };
        let cwd = self
            .store
            .read(|store| store.get(id).map(|tab| tab.cwd.clone()))
            .filter(|path| path.is_dir())
            .unwrap_or_else(home_dir);
        // A restarted spawned tab keeps its parent; the `--run` command is not repeated.
        let parent = self
            .store
            .read(|store| store.get(id).and_then(|tab| tab.parent));
        // The new surface comes first: should libghostty fail to make one, the dead one
        // stays in place WITH ITS BANNER instead of leaving a blank tab without a surface
        // and without ⏎ (SPEC §3.5.3, §4.3.4b). libghostty hosts the old view's layer, so
        // a restarted tab gets a fresh view.
        let created = self.new_view_and_surface(id, &cwd, false, parent, None);
        if created.is_none() {
            self.show_exit_banner(id, exit_code, self.active_id() == Some(id));
            return;
        }
        let (view, surface) = created.expect("checked above");
        // Whatever was detected, and any secure-input request, belonged to the old process tree.
        self.detect_forget(id);
        self.forget_secure_input(id);
        let old_view = runtime.view();
        old_view.set_surface(None);
        drop(runtime.surface.borrow_mut().take());
        old_view.removeFromSuperview();
        *runtime.view.borrow_mut() = view;
        *runtime.surface.borrow_mut() = Some(surface);
        self.store
            .update(|store| store.set_exited(id, restart_exit_state(true, exit_code)));
        self.reset_signals(id);
        if self.active_id() == Some(id) {
            self.show_tab(&runtime);
            self.focus_tab(&runtime);
            self.refresh_chrome(id);
        } else {
            self.hide_tab(id);
        }
    }

    /// Restart the active tab's shell if it exited (the banner's ⏎ path, SPEC §3.5.3).
    pub fn restart_active_if_exited(&self) {
        let Some(id) = self.active_id() else { return };
        let exited = self
            .store
            .read(|store| store.get(id).and_then(|tab| tab.exited));
        if let Some(code) = exited {
            self.restart_tab(id, code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_AUTO_RESTARTS, RESTART_WINDOW, RestartLimiter, close_others_targets,
        restart_exit_state, surface_error_notice,
    };
    use crate::tabs::TabId;
    use std::path::Path;
    use std::time::{Duration, Instant};

    #[test]
    fn a_dying_shell_gets_a_few_restarts_then_the_banner() {
        let mut limiter = RestartLimiter::default();
        let start = Instant::now();
        for _ in 0..MAX_AUTO_RESTARTS {
            assert!(limiter.allow(start), "within the limit");
        }
        assert!(!limiter.allow(start), "the loop is cut off");
        assert!(!limiter.allow(start + Duration::from_secs(1)));
        // a shell that lived for a while gets its restarts back: the window slid
        assert!(
            limiter.allow(start + RESTART_WINDOW + Duration::from_secs(1)),
            "an old burst no longer counts"
        );
    }

    /// A failed restart keeps the tab's exit (the code), so the banner shows and ⏎ can
    /// retry; a successful swap clears it (a fresh shell runs, SPEC §3.5.3).
    /// Close Others spares the pinned bookmarks (SPEC §3.17.3): only unpinned tabs other
    /// than `keep` are closed, so a bulk close cannot remove the bookmarks.
    #[test]
    fn close_others_spares_the_pinned_bookmarks() {
        let (a, b, c, d) = (TabId::new(), TabId::new(), TabId::new(), TabId::new());
        let tabs = [(a, false), (b, true), (c, false), (d, true)];
        assert_eq!(close_others_targets(&tabs, a), [c]);
        assert_eq!(close_others_targets(&tabs, c), [a]);
        assert_eq!(close_others_targets(&tabs, b), [a, c]);
        // keeping the only unpinned tab closes nothing, whatever is pinned
        let pinned_only = [(a, true), (b, true)];
        assert!(close_others_targets(&pinned_only, a).is_empty());
    }

    #[test]
    fn a_failed_restart_keeps_the_exit_a_successful_one_clears_it() {
        assert_eq!(restart_exit_state(true, 7), None);
        assert_eq!(restart_exit_state(false, 7), Some(7));
        assert_eq!(restart_exit_state(false, 0), Some(0));
    }

    #[test]
    fn the_notice_names_the_directory() {
        let text = surface_error_notice(Path::new("/Users/me/project"));
        assert_eq!(text, "Could not open a terminal in /Users/me/project");
        // short enough for the one-line pill
        assert!(text.chars().count() < 80);
    }

    #[test]
    fn the_notice_is_one_line() {
        let text = surface_error_notice(Path::new("/a"));
        assert!(!text.contains('\n'));
    }
}
