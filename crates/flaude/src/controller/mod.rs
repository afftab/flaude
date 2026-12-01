//! The application controller (SPEC §7.1.3, §7.2): the only place that mutates tab state.
//!
//! `Controller` owns the Ghostty app, the `TabStore`, and each tab's live view and surface.
//! Mutation entry points live in the submodules, one per intent, and every tab switch goes
//! through [`Controller::activate`]. It is a main-thread singleton reachable from C callbacks
//! and from views through the free functions at the bottom of this file.

mod actions;
mod activate;
mod agent_setup;
mod coalesce;
mod commands;
mod cwd;
mod detect;
mod ipc_handler;
mod jobs;
mod lifecycle;
mod notice;
pub(crate) mod platform;
mod reload;
mod runtime;
mod search;
mod secure_input;
mod session;
mod settings;
pub(crate) mod signal_save;
mod signals;
mod spawn;
mod theme_sync;
mod viewer;

pub(crate) use lifecycle::{RestartLimiter, close_others_targets};
pub use platform::{confirm_alert, defer, open_config, open_local_file, open_url};
pub use runtime::TabRuntime;
pub use search::{find_close, find_navigate, find_next, find_previous, find_text_changed};

use crate::agent_detect::{DetectSchedule, Detector};
use crate::delegate::AppDelegate;
use crate::ghostty::{self, Action, SurfaceHandle, Target};
use crate::instance::Role;
use crate::notify::Notifier;
use crate::status::TabStatus;
use crate::tabs::{Fields, SharedStore, StoreChange, TabId};
use crate::watch::FileWatcher;
use crate::window::MainWindow;
use coalesce::PendingUpdates;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use secure_input::SecureRequests;
use session::SessionState;
pub use settings::Settings;
use signals::StatusTracker;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

thread_local! {
    static CONTROLLER: RefCell<Option<Rc<Controller>>> = const { RefCell::new(None) };
}

/// The application controller: owns the store, the runtimes and every subsystem
/// (SPEC §7.1.3). One instance, installed as the main-thread singleton.
pub struct Controller {
    pub(crate) mtm: MainThreadMarker,
    pub store: Rc<SharedStore>,
    pub(crate) runtimes: RefCell<HashMap<TabId, Rc<TabRuntime>>>,
    pub(crate) window: Rc<MainWindow>,
    pub(crate) settings: RefCell<Rc<Settings>>,
    /// Target of menu actions; kept so the menu can be rebuilt when keybinds change.
    pub(crate) delegate: Retained<AppDelegate>,
    pub(crate) notifier: Notifier,
    pub(crate) watcher: RefCell<Option<FileWatcher>>,
    /// The worker-job watcher (SPEC §3.19.6); restarted when a worker tab appears.
    pub(crate) job_watcher: RefCell<Option<FileWatcher>>,
    pub(crate) session: SessionState,
    pub(crate) pending: PendingUpdates,
    pub(crate) status: StatusTracker,
    /// Automatic restarts per tab (`general.on_exit = "restart"`), for the loop limiter.
    pub(crate) auto_restarts: RefCell<HashMap<TabId, RestartLimiter>>,
    /// What agent each tab's foreground process is (SPEC §3.10), with its exit watcher.
    pub(crate) detector: Detector,
    /// Coalesces detection triggers into one check per tab (SPEC §3.10.2).
    pub(crate) detect_schedule: DetectSchedule,
    pub(crate) ipc: RefCell<Option<crate::ipc::Ipc>>,
    /// `FLAUDE_SOCKET`, `FLAUDE_CTL` and `PATH` for every tab shell (SPEC §7.5.1).
    pub(crate) agent_env: RefCell<Vec<(String, String)>>,
    /// Bumped on every find-field edit; a debounced search runs only if it is still current.
    pub(crate) search_generation: Cell<u64>,
    /// Bumped whenever a notice is shown; an older notice's auto-hide is then ignored.
    pub(crate) notice_generation: Cell<u64>,
    /// Set when a confirmation for quitting was already answered (e.g. via window close).
    pub(crate) skip_quit_confirm: Cell<bool>,
    /// The tabs whose programs asked for secure keyboard input (password prompts); applied
    /// only while active.
    pub(crate) secure_wanted: RefCell<SecureRequests>,
    pub(crate) secure_applied: Cell<bool>,
    pub(crate) app_active: Cell<bool>,
    #[cfg(debug_assertions)]
    pub(crate) debug_command: Cell<Option<String>>,
    /// Debounced `search:` bindings that actually ran this launch (debug only): the input
    /// driver's `expect-find-searches` asserts none ran after Find closed.
    #[cfg(debug_assertions)]
    pub(crate) debug_find_searches: Cell<usize>,
    /// Notifications posted this launch, for the input driver's `expect-notify` (debug only;
    /// a real system notification is never posted by a test).
    #[cfg(debug_assertions)]
    pub(crate) debug_notifications: RefCell<Vec<String>>,
    /// The sub-agent the viewer panel shows, if it is open (SPEC §3.18).
    pub(crate) viewer: RefCell<Option<viewer::ViewerState>>,
    // Last: libghostty must outlive everything above.
    pub(crate) ghostty: ghostty::App,
}

/// Everything `Controller::new` needs, gathered by the boot code.
pub struct ControllerParts {
    pub mtm: MainThreadMarker,
    /// Whether this launch owns the session (SPEC §3.17.4); kept by `SessionState`.
    pub role: Role,
    pub store: Rc<SharedStore>,
    pub window: Rc<MainWindow>,
    pub ghostty: ghostty::App,
    pub settings: Settings,
    pub delegate: Retained<AppDelegate>,
}

/// A tab's hue for the header dot: the theme's colour for its slot while
/// `sidebar.tab_colors` is on, nothing otherwise (SPEC §3.16.3c).
pub(crate) fn header_hue(slot: u8) -> Option<crate::theme::Rgba> {
    crate::theme::layout()
        .tab_colors
        .then(|| crate::theme::current().tab_hue(slot))
}

impl Controller {
    pub fn new(parts: ControllerParts) -> Controller {
        Controller {
            mtm: parts.mtm,
            store: parts.store,
            runtimes: RefCell::new(HashMap::new()),
            window: parts.window,
            settings: RefCell::new(Rc::new(parts.settings)),
            delegate: parts.delegate,
            notifier: Notifier::new(parts.mtm),
            watcher: RefCell::new(None),
            job_watcher: RefCell::new(None),
            session: SessionState::new(parts.role),
            pending: PendingUpdates::default(),
            status: StatusTracker::default(),
            auto_restarts: RefCell::new(HashMap::new()),
            detector: Detector::default(),
            detect_schedule: DetectSchedule::default(),
            ipc: RefCell::new(None),
            agent_env: RefCell::new(Vec::new()),
            search_generation: Cell::new(0),
            notice_generation: Cell::new(0),
            skip_quit_confirm: Cell::new(false),
            viewer: RefCell::new(None),
            secure_wanted: RefCell::new(SecureRequests::default()),
            secure_applied: Cell::new(false),
            app_active: Cell::new(false),
            #[cfg(debug_assertions)]
            debug_command: Cell::new(None),
            #[cfg(debug_assertions)]
            debug_find_searches: Cell::new(0),
            #[cfg(debug_assertions)]
            debug_notifications: RefCell::new(Vec::new()),
            ghostty: parts.ghostty,
        }
    }

    /// Publish this controller as the singleton and wire the store observer.
    /// Start the worker-job side (SPEC §3.19): the launch prune (§3.19.7) and the jobs
    /// watcher (§3.19.6). Called once from the boot sequence.
    pub fn start_jobs(&self) {
        jobs::start_jobs(self);
    }

    pub fn install(self: Rc<Self>) -> Rc<Controller> {
        CONTROLLER.with(|slot| *slot.borrow_mut() = Some(self.clone()));
        self.store.subscribe(|change| {
            if let Some(controller) = controller() {
                controller.on_store_change(change);
            }
        });
        self
    }

    /// The signal exit's share of a normal quit ([`Self::shutdown`] does the rest): the
    /// session save has already run; stop the IPC (which unlinks the control socket) and
    /// remove this process's Ghostty layer files. The instance lock is kernel-managed and
    /// needs nothing (SPEC §3.17.4). No surface teardown: the process exits right after.
    pub(crate) fn prepare_signal_exit(&self) {
        self.stop_ipc();
        crate::ghostty::cleanup_own_layers();
    }

    /// Drop the singleton and free every surface before libghostty goes away.
    pub fn shutdown() {
        crate::activity::close();
        let taken = CONTROLLER.with(|slot| slot.borrow_mut().take());
        if let Some(controller) = taken {
            // The final save must not depend on IPC teardown succeeding (SPEC §8.1.1).
            controller.save_state_now();
            controller.stop_ipc();
            controller.release_secure_input();
            // One launch leaves nothing behind: this process's Ghostty layer files go too.
            crate::ghostty::cleanup_own_layers();
            let runtimes: Vec<_> = controller
                .runtimes
                .borrow_mut()
                .drain()
                .map(|(_, rt)| rt)
                .collect();
            drop(runtimes);
        }
    }

    pub(crate) fn runtime(&self, id: TabId) -> Option<Rc<TabRuntime>> {
        self.runtimes.borrow().get(&id).cloned()
    }

    pub(crate) fn active_runtime(&self) -> Option<Rc<TabRuntime>> {
        let active = self.store.read(|store| store.active())?;
        self.runtime(active)
    }

    /// The active tab's hue, the colour the header's hue dot must carry (SPEC §3.16.3c).
    #[cfg(debug_assertions)]
    pub(crate) fn active_hue(&self) -> Option<crate::theme::Rgba> {
        let slot = self
            .store
            .read(|store| store.active_tab().map_or(0, |tab| tab.color.slot));
        header_hue(slot)
    }

    /// The active tab's live surface, if any.
    pub fn active_surface(&self) -> Option<SurfaceHandle> {
        self.active_runtime()?.handle()
    }

    /// The active tab id, if any.
    pub fn active_id(&self) -> Option<TabId> {
        self.store.read(|store| store.active())
    }

    /// Whether quitting or closing the window should ask first (SPEC §9.3).
    pub fn needs_confirm_quit(&self) -> bool {
        let wants_confirmation = self.settings().config.general.confirm_close_busy;
        wants_confirmation && self.ghostty.needs_confirm_quit()
    }

    /// The app became key or resigned key: tell libghostty and re-apply secure input.
    pub fn set_app_focus(&self, focused: bool) {
        self.ghostty.set_focus(focused);
        self.app_active.set(focused);
        self.apply_secure_input();
        if focused {
            self.clear_active_notification();
            // A `Done` on the active tab was posted while the app was in the background
            // (SPEC §7.7.2): the user is back, so the view acknowledges it (§7.2.2) —
            // the same clearing a tab activation does.
            if let Some(id) = self.active_id() {
                self.signals_on_activate(id);
            }
        }
    }

    /// A notification posted for the active tab while the app was in the background has been
    /// seen once the user is back (app active, main window key): remove it (SPEC §7.7.2).
    /// Selecting the tab itself is not enough, it emits no `Activated` when already active.
    fn clear_active_notification(&self) {
        if let Some(id) = self.active_id() {
            self.notifier.clear(id);
        }
    }

    /// The keyboard layout or input source changed: libghostty re-derives its key maps.
    pub fn keyboard_changed(&self) {
        self.ghostty.keyboard_changed();
    }

    /// React to store changes: window chrome, Dock badge, persisted state, notifications.
    fn on_store_change(self: &Rc<Self>, change: StoreChange) {
        match change {
            StoreChange::Updated(id, fields) => self.on_tab_updated(id, fields),
            StoreChange::Activated { new: Some(id), .. } => {
                self.notifier.clear(id);
                self.sync_pin_menu();
            }
            _ => {}
        }
        if session::change_persists(&change) {
            self.schedule_save();
        }
    }

    fn on_tab_updated(&self, id: TabId, fields: Fields) {
        let affects_chrome = fields.contains(Fields::TITLE)
            || fields.contains(Fields::EXITED)
            || fields.contains(Fields::COLOR);
        if affects_chrome && self.active_id() == Some(id) {
            self.refresh_chrome(id);
        }
        if fields.contains(Fields::STATUS) {
            self.update_dock_badge();
        }
        if fields.contains(Fields::PIN) && self.active_id() == Some(id) {
            self.sync_pin_menu();
        }
    }

    /// The menu item names the active tab's pin state (SPEC §3.17.3).
    fn sync_pin_menu(&self) {
        let pinned = self
            .store
            .read(|store| store.active_tab().is_some_and(|tab| tab.pinned));
        crate::menu::sync_pin_title(self.mtm, pinned);
    }

    /// The snapshot the menu validation decides from (SPEC §6.5): the tab count, the
    /// active tab's banner and search state, and whether its move shortcuts would do
    /// anything.
    pub(crate) fn menu_state(&self) -> crate::menu::MenuState {
        let active = self.active_id();
        let tab_count = self.store.read(|store| store.len());
        let active_exited = active.is_some_and(|id| {
            self.store
                .read(|store| store.get(id).is_some_and(|tab| tab.exited.is_some()))
        });
        let search_active = active
            .and_then(|id| self.runtime(id))
            .is_some_and(|runtime| runtime.search.borrow().is_some());
        let (can_move_up, can_move_down) = active.map_or((false, false), |id| {
            let up = self.store.read(|store| store.can_move_by(id, -1));
            let down = self.store.read(|store| store.can_move_by(id, 1));
            (up, down)
        });
        crate::menu::MenuState {
            tab_count,
            active_exited,
            search_active,
            can_move_up,
            can_move_down,
        }
    }

    /// Dock badge = number of tabs that need input (SPEC §7.7.4).
    fn update_dock_badge(&self) {
        let count = self.store.read(|store| {
            let tabs = store.tabs().iter();
            tabs.filter(|tab| tab.status == TabStatus::NeedsInput)
                .count()
        });
        crate::notify::set_dock_badge(self.mtm, count);
    }
}

// ---------------------------------------------------------------------------
// Free functions used by libghostty callbacks, the terminal view and the sidebar.
// ---------------------------------------------------------------------------

/// The controller, if installed and called from the main thread.
pub fn controller() -> Option<Rc<Controller>> {
    CONTROLLER.with(|slot| slot.borrow().clone())
}

/// Run `f` with the controller, doing nothing if it is not installed.
pub fn with_controller(f: impl FnOnce(&Rc<Controller>)) {
    if let Some(controller) = controller() {
        f(&controller);
    }
}

/// Handle one libghostty action for `target`; returns whether it was consumed.
pub fn dispatch_action(target: Target, action: Action) -> bool {
    match controller() {
        Some(controller) => controller.handle_action(target, action),
        None => false,
    }
}

/// The live surface of tab `id` (used by libghostty callbacks and the driver).
pub fn surface_for(id: TabId) -> Option<SurfaceHandle> {
    controller()?.runtime(id)?.handle()
}

/// libghostty reports a surface closed: confirm-quit if processes survive (SPEC §7.2.3).
pub fn on_close_surface(id: TabId, process_alive: bool) {
    with_controller(|controller| {
        if controller.runtime(id).is_none() {
            return;
        }
        if process_alive {
            controller.request_close_tab(id);
        } else {
            controller.close_tab_now(id);
        }
    });
}

/// A key arrived while the exit banner is showing: ⏎ restarts, everything else is ignored.
pub fn on_exited_key(id: TabId, keycode: u16) {
    const RETURN: u16 = 36;
    const KEYPAD_ENTER: u16 = 76;
    if keycode != RETURN && keycode != KEYPAD_ENTER {
        return;
    }
    defer(move || {
        with_controller(|controller| {
            // The banner only shows for an exited tab; the code travels with the restart
            // so a failed surface creation can keep the banner up (SPEC §3.5.3).
            let Some(code) = controller
                .store
                .read(|store| store.get(id).and_then(|tab| tab.exited))
            else {
                return;
            };
            controller.restart_tab(id, code);
        });
    });
}

/// The terminal view gained focus: a bell indicator is considered seen.
pub fn on_view_focused(id: TabId) {
    with_controller(|controller| controller.signals_seen(id));
}

/// The system appearance changed: re-apply the scheme (SPEC §3.14.3).
pub fn on_view_appearance_changed() {
    with_controller(|controller| controller.on_appearance_changed());
}

/// Sidebar and menu entry points. Each is one user intent (SPEC §7.1.3a).
pub fn ui_activate(id: TabId) {
    with_controller(|controller| controller.activate(id));
}

pub fn ui_close_tab(id: TabId) {
    defer(move || with_controller(|controller| controller.request_close_tab(id)));
}

pub use viewer::{ui_close_viewer, ui_open_subagent};

pub fn ui_close_others(id: TabId) {
    defer(move || with_controller(|controller| controller.close_others(id)));
}

pub fn ui_duplicate_tab(id: TabId) {
    with_controller(|controller| controller.duplicate_tab(id));
}

/// Detach a spawned tab from its parent (SPEC §3.9.5).
pub fn ui_detach_tab(id: TabId) {
    with_controller(|controller| controller.detach_tab(id));
}

/// Pin or unpin a tab from the sidebar's context menu (SPEC §3.17.3).
pub fn ui_set_pinned(id: TabId, pinned: bool) {
    with_controller(|controller| controller.set_pinned(id, pinned));
}

/// Choose a tab's colour from the context menu (SPEC §3.16.2).
pub fn ui_set_tab_color(id: TabId, slot: Option<u8>) {
    with_controller(|controller| controller.set_tab_color(id, slot));
}

pub fn ui_new_tab() {
    with_controller(|controller| {
        controller.new_tab(None, true);
    });
}

/// The sidebar gear and the ⌘, menu item: open (or focus) Settings.
pub fn ui_open_settings() {
    crate::settings_window::open();
}

/// The Activity panel (SPEC §3.15): View ▸ Activity, ⌘⌥M, the gear menu and Settings ▸
/// Activity all land here. One panel, reused; opening it starts sampling, closing it stops.
pub fn open_activity_panel() {
    crate::activity::open();
}

/// A notification was clicked: select its tab (the identifier is the tab id).
pub fn activate_from_notification(identifier: &str) {
    let Ok(uuid) = uuid::Uuid::parse_str(identifier) else {
        return;
    };
    ui_activate(TabId(uuid));
}

pub fn ui_focus_terminal() {
    with_controller(|controller| controller.focus_terminal());
}
