//! Handling of libghostty actions (SPEC §4.5), split by concern so each handler stays small.

use super::{Controller, defer, open_config, open_url, with_controller};
use crate::config::OnExit;
use crate::ghostty::{Action, CloseTabMode, GotoTab, Target};
use crate::notify::NotificationKind;
use crate::tabs::TabId;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSCursor};
use std::rc::Rc;

/// Which tab an action targets, and whether that tab is the visible one.
#[derive(Clone, Copy)]
struct Ctx {
    tab: Option<TabId>,
    is_active: bool,
}

impl Controller {
    fn tab_for_target(&self, target: Target) -> Option<TabId> {
        match target {
            Target::Surface(Some(id)) if self.runtimes.borrow().contains_key(&id) => Some(id),
            Target::Surface(_) => None,
            Target::App => self.store.read(|s| s.active()),
        }
    }

    /// Entry point from the C callback. Returns `true` if the action was handled.
    pub fn handle_action(self: &Rc<Self>, target: Target, action: Action) -> bool {
        let tab = self.tab_for_target(target);
        let is_active = tab.is_some() && tab == self.store.read(|s| s.active());
        let ctx = Ctx { tab, is_active };
        // A title change, a finished command or a prompt mark may follow a `cd`; the
        // terminal's `PWD` action never arrives (SPEC §3.4.2).
        if let Some(tab) = tab
            && super::cwd::action_refreshes_cwd(&action)
        {
            self.refresh_cwd(tab);
        }
        match action {
            Action::Quit
            | Action::NewTab
            | Action::CloseTab(_)
            | Action::GotoTab(_)
            | Action::MoveTab(_) => self.tab_action(ctx, action),
            Action::SetTitle(_) | Action::SetTabTitle(_) | Action::Pwd(_) => {
                self.metadata_action(ctx, action)
            }
            Action::MouseShape(_)
            | Action::MouseVisible(_)
            | Action::MouseOverLink(_)
            | Action::OpenUrl(_) => self.pointer_action(ctx, action),
            Action::RingBell
            | Action::ShowChildExited { .. }
            | Action::DesktopNotification { .. }
            | Action::ProgressReport { .. }
            | Action::CommandFinished
            | Action::ShellReady => self.status_action(ctx, action),
            Action::StartSearch(_)
            | Action::EndSearch
            | Action::SearchTotal(_)
            | Action::SearchSelected(_) => self.search_action(ctx, action),
            other => self.app_action(ctx, other),
        }
    }

    fn tab_action(self: &Rc<Self>, ctx: Ctx, action: Action) -> bool {
        match action {
            Action::Quit => {
                defer(quit_app);
                true
            }
            Action::NewTab => {
                let cwd = ctx
                    .tab
                    .and_then(|t| self.store.read(|s| s.get(t).map(|t| t.cwd.clone())));
                let controller = self.clone();
                defer(move || {
                    controller.new_tab(cwd, true);
                });
                true
            }
            Action::CloseTab(mode) => self.close_tab_action(ctx, mode),
            Action::GotoTab(g) => self.goto_tab_action(g),
            Action::MoveTab(amount) => {
                if let Some(t) = ctx.tab {
                    self.store.update(|s| s.move_by(t, amount));
                }
                true
            }
            _ => false,
        }
    }

    fn close_tab_action(self: &Rc<Self>, ctx: Ctx, mode: CloseTabMode) -> bool {
        let Some(t) = ctx.tab else { return false };
        let controller = self.clone();
        defer(move || match mode {
            CloseTabMode::This => controller.request_close_tab(t),
            CloseTabMode::Other => controller.close_others(t),
            CloseTabMode::Right => controller.close_right_of(t),
        });
        true
    }

    fn goto_tab_action(self: &Rc<Self>, goto: GotoTab) -> bool {
        let dest = self.store.read(|s| match goto {
            GotoTab::Previous => s.neighbor(-1),
            GotoTab::Next => s.neighbor(1),
            GotoTab::Last => s.last(),
            GotoTab::Index(n) => s.nth(n),
        });
        if let Some(d) = dest {
            let controller = self.clone();
            defer(move || controller.activate(d));
        }
        true
    }

    /// Title and directory changes are also detection triggers (SPEC §3.10.2): a program
    /// that sets the terminal title may just have started.
    fn metadata_action(self: &Rc<Self>, ctx: Ctx, action: Action) -> bool {
        let Some(tab) = ctx.tab else { return true };
        match action {
            Action::SetTitle(title) | Action::SetTabTitle(title) => self.queue_title(tab, title),
            Action::Pwd(raw) => self.queue_pwd(tab, &raw),
            _ => {}
        }
        self.detect_trigger(tab);
        true
    }

    fn search_action(&self, ctx: Ctx, action: Action) -> bool {
        let Some(tab) = ctx.tab else { return false };
        match action {
            Action::StartSearch(needle) => self.search_started(tab, needle),
            Action::EndSearch => self.search_ended(tab),
            Action::SearchTotal(total) => self.search_total(tab, total),
            Action::SearchSelected(selected) => self.search_selected(tab, selected),
            _ => {}
        }
        true
    }

    fn pointer_action(&self, ctx: Ctx, action: Action) -> bool {
        match action {
            Action::MouseShape(shape) => {
                if let Some(rt) = ctx.tab.and_then(|t| self.runtime(t)) {
                    rt.view().set_cursor_shape(shape);
                }
            }
            Action::MouseVisible(visible) => NSCursor::setHiddenUntilMouseMoves(!visible),
            Action::MouseOverLink(url) if ctx.is_active => self.window.set_link(url.as_deref()),
            Action::OpenUrl(url) => defer(open_url_work(url)),
            _ => {}
        }
        true
    }

    fn status_action(self: &Rc<Self>, ctx: Ctx, action: Action) -> bool {
        match action {
            Action::ShowChildExited { code } => return self.child_exited(ctx, code),
            Action::RingBell => self.ring_bell(ctx),
            Action::DesktopNotification { title, body } => {
                self.desktop_notification(ctx, &title, &body);
            }
            Action::ProgressReport { state } => self.progress(ctx, state),
            Action::CommandFinished => self.command_finished(ctx),
            Action::ShellReady => self.shell_ready(ctx),
            _ => {}
        }
        true
    }

    fn ring_bell(&self, ctx: Ctx) {
        if let Some(tab) = ctx.tab {
            self.signal_bell(tab);
        }
    }

    /// OSC 9 / 777: mark the tab and, if it matters, notify (SPEC §7.3.2, §7.7.2).
    fn desktop_notification(&self, ctx: Ctx, title: &str, body: &str) {
        let Some(tab) = ctx.tab else { return };
        self.signal_notification(tab);
        self.post_notification(tab, Some(NotificationKind::Desktop), title, body);
    }

    /// The shell exited: banner, close or restart, per `general.on_exit` (SPEC §3.5.3).
    fn child_exited(&self, ctx: Ctx, code: u32) -> bool {
        let Some(t) = ctx.tab else { return false };
        // The shell is gone, and with it the process tree any detected agent and any hook
        // state came from: no stale detection or Working row may outlive it (SPEC §3.10.1).
        self.detect_forget(t);
        self.reset_hook_state(t);
        // A worker whose wrapper died with the process tree reads as lost (SPEC §3.19.4c).
        self.job_child_ended(t);
        match self.settings().config.general.on_exit {
            OnExit::Banner => self.show_exit_banner(t, code, ctx.is_active),
            OnExit::Close => defer(move || with_controller(|c| c.close_tab_now(t))),
            OnExit::Restart => {
                // A shell that dies at once gets a few restarts, then the banner (SPEC §3.5.3).
                if self.auto_restart_allowed(t) {
                    defer(move || with_controller(|c| c.restart_tab(t, code)));
                } else {
                    self.show_exit_banner(t, code, ctx.is_active);
                }
            }
        }
        true
    }

    pub(crate) fn show_exit_banner(&self, tab: TabId, code: u32, is_active: bool) {
        self.store.update(|store| store.set_exited(tab, Some(code)));
        if let Some(runtime) = self.runtime(tab) {
            runtime.view().set_exited(true);
        }
        if is_active {
            self.refresh_chrome(tab);
        }
    }

    fn progress(&self, ctx: Ctx, state: u32) {
        let Some(tab) = ctx.tab else { return };
        let working = state != ghostty_sys::GHOSTTY_PROGRESS_STATE_REMOVE;
        self.signal_progress(tab, working);
    }

    /// A command finished (OSC 133 D): the shell is usually the foreground process again,
    /// so the finished program may have been an agent (SPEC §3.10.2).
    fn command_finished(self: &Rc<Self>, ctx: Ctx) {
        if let Some(tab) = ctx.tab {
            self.signal_command_finished(tab);
            self.detect_trigger(tab);
            // The wrapper's command ended in its tab: one lock probe for `lost`
            // (SPEC §3.19.4c, §3.19.6).
            self.job_child_ended(tab);
        }
    }

    /// The shell printed a prompt mark: check what runs in the tab (SPEC §3.10.2).
    fn shell_ready(self: &Rc<Self>, ctx: Ctx) {
        if let Some(tab) = ctx.tab {
            self.detect_trigger(tab);
        }
    }

    /// Actions that concern the app rather than a tab.
    fn app_action(self: &Rc<Self>, ctx: Ctx, action: Action) -> bool {
        match action {
            Action::Render => true,
            Action::ConfigChange(raw) => {
                self.on_config_change(raw);
                true
            }
            Action::CellSize => {
                let controller = self.clone();
                defer(move || controller.sync_terminal_metrics());
                true
            }
            Action::ReloadConfig { soft } => {
                let controller = self.clone();
                defer(move || controller.reload_config(soft));
                true
            }
            Action::OpenConfig => {
                // Opening the config hands the window to another app right away, which can
                // resign the key window and re-enter libghostty: not inside the callback.
                defer(open_config);
                true
            }
            Action::SecureInput(mode) => {
                // The request belongs to the surface it came from (SPEC §4.5).
                match ctx.tab {
                    Some(tab) => self.set_secure_input_wanted(tab, mode),
                    None => return false,
                }
                true
            }
            Action::RendererHealth { healthy } => {
                log_renderer_health(healthy);
                if !healthy {
                    self.show_notice(RENDERER_NOTICE);
                }
                true
            }
            Action::Ignored(tag) => {
                tracing::debug!("ignored ghostty action tag={tag}");
                false
            }
            _ => false,
        }
    }
}

/// The whole open of a clicked link, as deferred work: `open_url` may ask first (a modal
/// alert for every non-web target, SPEC §4.4), and a modal inside the libghostty action
/// callback can deadlock — showing the alert makes the window resign key, which re-enters
/// libghostty's focus path while the vendored `mouseButtonCallback` still holds the
/// renderer mutex across link processing. Building this closure does nothing; `defer`
/// runs it after the callback stack has unwound (the clipboard prompts' pattern).
fn open_url_work(url: String) -> impl FnOnce() + 'static {
    move || open_url(&url)
}

fn quit_app() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).terminate(None);
    }
}

/// What the notice pill says while Ghostty's renderer is unhealthy (SPEC §4.5.1): one
/// line, no new UI — the pill every other problem uses.
const RENDERER_NOTICE: &str = "The terminal renderer reported a problem; output may be stale.";

fn log_renderer_health(healthy: bool) {
    if healthy {
        tracing::info!("renderer healthy");
    } else {
        tracing::error!("renderer reported unhealthy");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Building the deferred open must not itself prompt or open: the confirm alert (and
    /// the workspace open) belong to the deferred run, after the libghostty callback
    /// returned. The routing is proven by the driver script `open-url-deferred.ui`,
    /// whose `open-url` command fails when the open starts inside `handle_action`.
    #[test]
    fn building_the_open_url_work_shows_nothing() {
        // a Confirm-class target: inline handling would run `runModal` right here
        let work = open_url_work("/tmp/report.pdf".to_string());
        drop(work);
    }
}
