//! Flaude: a native macOS terminal with a tabs sidebar, embedding libghostty.

mod activity;
mod agent_detect;
mod agent_hooks;
mod boot;
mod clipboard;
mod config;
mod config_edit;
mod controller;
#[cfg(debug_assertions)]
mod debug_hooks;
#[cfg(debug_assertions)]
mod debug_input;
mod delegate;
mod ghostty;
mod instance;
mod ipc;
mod keybinds;
mod menu;
mod notify;
mod persist;
mod settings_window;
mod sidebar;
mod status;
mod subagent_view;
mod tabs;
mod terminal_view;
mod theme;
mod themes;
mod title_log;
mod watch;
mod widgets;
mod window;
mod worker_seed;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "flaude=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let mtm = MainThreadMarker::new().expect("must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate = delegate::AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::<dyn NSApplicationDelegate>::from_ref(
        &*delegate,
    )));
    app.run();
}
