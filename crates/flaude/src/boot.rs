//! Application start-up (SPEC §9.1): libghostty, window, controller, first tab.

use crate::config::Config;
use crate::controller::{Controller, ControllerParts, Settings};
use crate::delegate::AppDelegate;
use crate::ghostty;
use crate::instance::{self, Role};
use crate::menu;
use crate::persist::{self, Loaded, State, WindowState};
use crate::tabs::SharedStore;
use crate::theme;
use crate::window::MainWindow;
use objc2::runtime::ProtocolObject;
use objc2::sel;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{NSAlert, NSApplication};
use objc2_foundation::{NSDistributedNotificationCenter, NSString};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Create libghostty, the window and the controller, then restore or open the tabs.
pub fn boot(mtm: MainThreadMarker, delegate: &AppDelegate) {
    let role = acquire_role();
    let settings = Settings::new(Config::load());
    theme::set_layout(settings.layout());
    menu::install(mtm, delegate, &settings.keybinds);
    let extra = settings.config.ghostty_extra_config();
    let (themes, theme_notices) =
        crate::themes::resolved_themes_reported(&settings.config.appearance, extra.as_deref());
    let Some(ghostty_app) = start_ghostty(mtm, extra.as_deref(), &themes) else {
        return;
    };
    let diagnostics = ghostty_app.with_config(|config| config.diagnostics.clone());
    let (saved, quarantined) = saved_for_role(role);

    let store = SharedStore::new();
    let window = MainWindow::new(
        mtm,
        store.clone(),
        ProtocolObject::from_ref(delegate),
        ProtocolObject::from_ref(delegate),
        delegate,
    );
    window.restore(&window_state_for(&saved, &settings), mtm);
    let parts = ControllerParts {
        mtm,
        role,
        store,
        window: window.clone(),
        ghostty: ghostty_app,
        settings,
        delegate: delegate.retain(),
    };
    let controller = install_controller(parts);
    controller.apply_appearance();
    controller.resolve_scheme_config();
    observe_input_source(delegate);
    show_window(mtm, &window);
    controller.start_ipc();
    // Worker jobs (SPEC §3.19): prune old finished jobs once (§3.19.7) and watch the jobs
    // root for worker tabs' states (§3.19.6).
    controller.start_jobs();
    controller.start_session(saved);
    // SIGTERM/SIGHUP save the session before the app exits (SPEC §8.1.1).
    crate::controller::signal_save::install();
    #[cfg(debug_assertions)]
    crate::debug_hooks::run(&controller);
    window.sidebar.sync();
    controller.focus_terminal();
    controller.announce_startup_problems(&diagnostics, &theme_notices);
    if let Some(backup) = quarantined {
        controller.show_notice(&format!(
            "Saved session was unreadable; backed up to {}",
            backup.display()
        ));
    }
    controller.ensure_agent_hooks();
    controller.restart_watcher();
    tracing::info!("flaude started");
}

/// Take the instance lock and decide owner/guest (SPEC §3.17.4). The lock comes
/// first: it decides whether this launch may read the session at all, and a
/// guest's first log line says so.
fn acquire_role() -> Role {
    match instance::Instance::acquire(&persist::state_dir()) {
        Ok(instance) => {
            let role = instance.role();
            std::mem::forget(instance);
            role
        }
        Err(error) => {
            tracing::warn!("cannot take the instance lock: {error}");
            Role::Guest
        }
    }
}

/// A guest never reads `state.json` (SPEC §3.17.4).
fn saved_for_role(role: Role) -> (Option<State>, Option<PathBuf>) {
    match role {
        Role::Owner => load_saved_state(),
        Role::Guest => (None, None),
    }
}

/// The saved state (if any) and, if a corrupt file was set aside, where it went.
fn load_saved_state() -> (Option<State>, Option<PathBuf>) {
    match persist::load_from(&persist::state_dir()) {
        Loaded::Restored(state) => (Some(state), None),
        Loaded::Missing => (None, None),
        Loaded::Quarantined { backup } => (None, backup),
    }
}

/// Saved window layout with the sidebar width decided by [`persist::launch_sidebar_width`],
/// or the configured default sidebar width on a first run.
fn window_state_for(saved: &Option<State>, settings: &Settings) -> WindowState {
    let config_width = settings.config.sidebar.width;
    match saved {
        Some(state) => WindowState {
            sidebar_width: persist::launch_sidebar_width(&state.window, config_width),
            ..state.window.clone()
        },
        None => WindowState {
            sidebar_width: config_width,
            ..WindowState::default()
        },
    }
}

fn show_window(mtm: MainThreadMarker, window: &Rc<MainWindow>) {
    window.window.makeKeyAndOrderFront(None);
    window.sidebar.set_window_key(window.window.isKeyWindow());
    activate_app(mtm);
    // AppKit lays the title bar out after this call returns; reapply once it has.
    let deferred = window.clone();
    crate::controller::defer(move || deferred.layout_traffic_lights());
}

/// `ghostty_init`, config and app; shows an alert and returns `None` on failure.
fn start_ghostty(
    mtm: MainThreadMarker,
    extra: Option<&Path>,
    themes: &crate::themes::ResolvedThemes,
) -> Option<ghostty::App> {
    if let Err(error) = ghostty::init() {
        fatal(mtm, &format!("Could not initialise libghostty: {error}"));
        return None;
    }
    let app = match ghostty::App::new(ghostty::Config::load(extra, themes)) {
        Ok(app) => app,
        Err(error) => {
            fatal(mtm, &format!("Could not start libghostty: {error}"));
            return None;
        }
    };
    theme::set(app.with_config(|config| config.view().theme_inputs(extra)));
    app.set_focus(NSApplication::sharedApplication(mtm).isActive());
    Some(app)
}

/// Build the controller, publish it as the singleton, and wire theme observers.
fn install_controller(parts: ControllerParts) -> Rc<Controller> {
    let window = parts.window.clone();
    let controller = Rc::new(Controller::new(parts)).install();
    controller.apply_theme();
    theme::subscribe(move |_| window.apply_theme());
    controller
}

/// System notifications the delegate reacts to: input-source changes (SPEC §4.3.3f) and
/// light/dark appearance changes (SPEC §3.6.2).
fn observe_input_source(delegate: &AppDelegate) {
    let center = NSDistributedNotificationCenter::defaultCenter();
    let observed = [
        (
            "com.apple.Carbon.TISNotifySelectedKeyboardInputSourceChanged",
            sel!(keyboardChanged:),
        ),
        (
            "AppleInterfaceThemeChangedNotification",
            sel!(appearanceChanged:),
        ),
    ];
    for (name, selector) in observed {
        let name = NSString::from_str(name);
        // SAFETY: the selectors are implemented on the delegate; the names are plain strings.
        unsafe { center.addObserver_selector_name_object(delegate, selector, Some(&name), None) };
    }
}

fn activate_app(mtm: MainThreadMarker) {
    // Debug aid: don't steal focus from the developer's other windows.
    #[cfg(debug_assertions)]
    if std::env::var_os("FLAUDE_NO_ACTIVATE").is_some() {
        return;
    }
    let app = NSApplication::sharedApplication(mtm);
    #[allow(deprecated)] // `activate()` is not available on the macOS versions we target.
    app.activateIgnoringOtherApps(true);
}

fn fatal(mtm: MainThreadMarker, message: &str) {
    tracing::error!("{message}");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("Flaude cannot start"));
    alert.setInformativeText(&NSString::from_str(message));
    alert.runModal();
    NSApplication::sharedApplication(mtm).terminate(None);
}
