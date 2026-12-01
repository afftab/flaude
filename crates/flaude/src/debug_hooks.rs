//! Developer aids, compiled into debug builds only.
//!
//! - `FLAUDE_DEBUG_INPUT=<script>`: play input-driver scripts (`debug_input`, SPEC §11.4).
//! - `FLAUDE_DEBUG_TABS=<n>`: open `n` extra tabs.
//! - `FLAUDE_DEBUG_CWDS=<dir,dir,…>`: open one extra tab per directory (instead of `_TABS`).
//! - `FLAUDE_DEBUG_RENAME=<index>:<title>`: give a tab a custom title.
//! - `FLAUDE_DEBUG_ACTIVE=<index>`: activate that tab at the end of start-up.
//! - `FLAUDE_DEBUG_CMD=<cmd>`: open one tab running `cmd` instead of the shell.
//! - `FLAUDE_DEBUG_STATUS=<list>`: set statuses on the first tabs, comma separated
//!   (`attention`, `done`, `bell`, `working`, `error`, `-` for none).
//! - `FLAUDE_DEBUG_HOVER=<row>`: show the hover state on that row (0-based).
//! - `FLAUDE_DEBUG_HOVER_AFTER=<seconds>:<row>`: the same, after a delay (for rows that only
//!   exist once hook events have arrived, e.g. sub-agent rows).
//! - `FLAUDE_DEBUG_CLICK_AFTER=<seconds>:<row>[,…]`: click that row after a delay, through the
//!   same path as `rowClicked:` (a sub-agent row selects its parent tab). Synthetic mouse
//!   events posted to the process do not reach the table, so this is how tests click.
//! - `FLAUDE_DEBUG_MOVE_AFTER=<seconds>:<offset>`: move the active tab by `offset` after a
//!   delay (reordering a tab that has sub-agent rows).
//! - `FLAUDE_DEBUG_CLOSE_AFTER=<seconds>:<index>`: close a tab after a delay through the same
//!   path as the close button (index among real tabs in display order).
//! - `FLAUDE_DEBUG_DETACH_AFTER=<seconds>:<index>`: detach a spawned tab after a delay through
//!   the same path as the context menu's Detach from Parent.
//! - `FLAUDE_DEBUG_REVEAL_AFTER=<seconds>:<index>`: reveal that tab's working directory after
//!   a delay, through the same path as the context menu's Reveal in Finder (the
//!   external-effect seam records the request; nothing really opens, SPEC §11.4).
//! - `FLAUDE_DEBUG_FIND=<needle>`: open the find pill and search for `needle` after a moment.
//! - `FLAUDE_DEBUG_QUIT_AFTER=<seconds>`: quit through the normal path (tests state saving).
//! - `FLAUDE_DEBUG_COLLAPSE=1`: hide the sidebar at start-up.
//! - `FLAUDE_DEBUG_RENDER=1`: keep rendering even if the window is not on screen (screenshots).
//! - `FLAUDE_DEBUG_KEY=1`: draw the sidebar as if the window were key.
//! - `FLAUDE_NO_ACTIVATE=1`: never steal focus from the developer's other windows.

use crate::controller::Controller;
use crate::status::TabStatus;
use std::path::PathBuf;
use std::rc::Rc;

fn parse_status(word: &str) -> Option<TabStatus> {
    match word.trim() {
        "attention" => Some(TabStatus::NeedsInput),
        "done" => Some(TabStatus::Done),
        "bell" => Some(TabStatus::Bell),
        "working" => Some(TabStatus::Working),
        _ => None,
    }
}

fn open_extra_tabs(controller: &Rc<Controller>) {
    if let Ok(list) = std::env::var("FLAUDE_DEBUG_CWDS") {
        for directory in list.split(',').filter(|part| !part.is_empty()) {
            controller.new_tab(Some(PathBuf::from(directory)), true);
        }
    } else {
        let requested = std::env::var("FLAUDE_DEBUG_TABS").ok();
        let count = requested.and_then(|value| value.parse::<usize>().ok());
        for _ in 0..count.unwrap_or(0) {
            controller.new_tab(Some(PathBuf::from("/tmp")), true);
        }
    }
    if let Ok(command) = std::env::var("FLAUDE_DEBUG_CMD") {
        controller.debug_command.set(Some(command));
        controller.new_tab(Some(PathBuf::from("/tmp")), true);
    }
}

fn apply_statuses(controller: &Rc<Controller>) {
    let Ok(list) = std::env::var("FLAUDE_DEBUG_STATUS") else {
        return;
    };
    let ids: Vec<_> = controller
        .store
        .read(|store| store.tabs().iter().map(|tab| tab.id).collect());
    for (id, word) in ids.into_iter().zip(list.split(',')) {
        if let Some(status) = parse_status(word) {
            controller.debug_set_status(id, status);
        }
    }
}

/// Test launches follow the developer across Spaces so screenshots always find the window.
fn join_all_spaces(controller: &Rc<Controller>) {
    if std::env::var_os("FLAUDE_NO_ACTIVATE").is_none() {
        return;
    }
    let behavior = objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces;
    controller.window.window.setCollectionBehavior(behavior);
}

/// Open the find pill, then search once the shell has printed something to find.
fn open_find(controller: &Rc<Controller>) {
    let Ok(needle) = std::env::var("FLAUDE_DEBUG_FIND") else {
        return;
    };
    controller.run_binding("start_search");
    let controller = controller.clone();
    crate::controller::platform::defer_after(std::time::Duration::from_secs(1), move || {
        controller.run_binding(&format!("search:{needle}"));
    });
}

/// Hover a row after a delay, so sub-agent rows (which appear only after hook events) can be
/// screenshotted in their hover state.
fn hover_later(controller: &Rc<Controller>) {
    let Ok(spec) = std::env::var("FLAUDE_DEBUG_HOVER_AFTER") else {
        return;
    };
    let Some((seconds, row)) = spec.split_once(':') else {
        return;
    };
    let (Ok(seconds), Ok(row)) = (seconds.parse::<u64>(), row.parse::<usize>()) else {
        return;
    };
    let controller = controller.clone();
    crate::controller::platform::defer_after(std::time::Duration::from_secs(seconds), move || {
        controller.window.sidebar.debug_hover_row(row);
    });
}

/// Click rows after delays (`<seconds>:<row>`, comma separated), for rows that exist only once
/// hook events have arrived.
fn click_later(controller: &Rc<Controller>) {
    let Ok(specs) = std::env::var("FLAUDE_DEBUG_CLICK_AFTER") else {
        return;
    };
    for spec in specs.split(',').filter(|part| !part.is_empty()) {
        let Some((seconds, row)) = spec.split_once(':') else {
            continue;
        };
        let (Ok(seconds), Ok(row)) = (seconds.parse::<u64>(), row.parse::<usize>()) else {
            continue;
        };
        let controller = controller.clone();
        crate::controller::platform::defer_after(
            std::time::Duration::from_secs(seconds),
            move || {
                controller.window.sidebar.debug_click_row(row);
            },
        );
    }
}

/// Close a tab after a delay, through the same path as the close button, ⌘W and the context
/// menu (`<seconds>:<index>`, the index of a real tab in display order when the delay ends,
/// so tests can close tabs spawned after start-up).
fn close_later(controller: &Rc<Controller>) {
    let Ok(spec) = std::env::var("FLAUDE_DEBUG_CLOSE_AFTER") else {
        return;
    };
    let Some((seconds, index)) = parse_delayed_index(&spec) else {
        return;
    };
    let controller = controller.clone();
    crate::controller::platform::defer_after(std::time::Duration::from_secs(seconds), move || {
        if let Some(id) = tab_ids(&controller).get(index).copied() {
            crate::controller::ui_close_tab(id);
        }
    });
}

/// Detach a tab from its parent after a delay, through the same path as the context menu's
/// Detach from Parent (`<seconds>:<index>`, resolved when the delay ends).
fn detach_later(controller: &Rc<Controller>) {
    let Ok(spec) = std::env::var("FLAUDE_DEBUG_DETACH_AFTER") else {
        return;
    };
    let Some((seconds, index)) = parse_delayed_index(&spec) else {
        return;
    };
    let controller = controller.clone();
    crate::controller::platform::defer_after(std::time::Duration::from_secs(seconds), move || {
        if let Some(id) = tab_ids(&controller).get(index).copied() {
            crate::controller::ui_detach_tab(id);
        }
    });
}

/// Reveal a tab's working directory after a delay, through the same path as the context
/// menu's Reveal in Finder (`<seconds>:<index>`, resolved when the delay ends).
fn reveal_later(controller: &Rc<Controller>) {
    let Ok(spec) = std::env::var("FLAUDE_DEBUG_REVEAL_AFTER") else {
        return;
    };
    let Some((seconds, index)) = parse_delayed_index(&spec) else {
        return;
    };
    let controller = controller.clone();
    crate::controller::platform::defer_after(std::time::Duration::from_secs(seconds), move || {
        let Some(id) = tab_ids(&controller).get(index).copied() else {
            return;
        };
        controller.window.sidebar.debug_reveal_tab(id);
    });
}

/// `<seconds>:<index>` as used by the delayed debug hooks.
fn parse_delayed_index(spec: &str) -> Option<(u64, usize)> {
    let (seconds, index) = spec.split_once(':')?;
    let seconds = seconds.parse::<u64>().ok()?;
    let index = index.parse::<usize>().ok()?;
    Some((seconds, index))
}

/// Reorder the active tab after a delay (sub-agent rows exist only once hook events arrive).
fn move_later(controller: &Rc<Controller>) {
    let Ok(spec) = std::env::var("FLAUDE_DEBUG_MOVE_AFTER") else {
        return;
    };
    let Some((seconds, offset)) = spec.split_once(':') else {
        return;
    };
    let (Ok(seconds), Ok(offset)) = (seconds.parse::<u64>(), offset.parse::<isize>()) else {
        return;
    };
    let controller = controller.clone();
    crate::controller::platform::defer_after(std::time::Duration::from_secs(seconds), move || {
        controller.move_active_tab(offset);
    });
}

/// Tab ids in display order.
fn tab_ids(controller: &Rc<Controller>) -> Vec<crate::tabs::TabId> {
    controller
        .store
        .read(|store| store.tabs().iter().map(|tab| tab.id).collect())
}

fn apply_rename(controller: &Rc<Controller>) {
    let Ok(spec) = std::env::var("FLAUDE_DEBUG_RENAME") else {
        return;
    };
    let Some((index, title)) = spec.split_once(':') else {
        return;
    };
    let Ok(index) = index.parse::<usize>() else {
        return;
    };
    if let Some(id) = tab_ids(controller).get(index) {
        controller.store.update(|store| store.rename(*id, title));
    }
}

fn activate_requested(controller: &Rc<Controller>) {
    let requested = std::env::var("FLAUDE_DEBUG_ACTIVE").ok();
    let Some(index) = requested.and_then(|value| value.parse::<usize>().ok()) else {
        return;
    };
    if let Some(id) = tab_ids(controller).get(index) {
        controller.activate(*id);
    }
}

fn quit_later() {
    let seconds = std::env::var("FLAUDE_DEBUG_QUIT_AFTER").ok();
    let Some(seconds) = seconds.and_then(|value| value.parse::<u64>().ok()) else {
        return;
    };
    crate::controller::platform::defer_after(std::time::Duration::from_secs(seconds), || {
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            objc2_app_kit::NSApplication::sharedApplication(mtm).terminate(None);
        }
    });
}

pub fn run(controller: &Rc<Controller>) {
    crate::debug_input::start(controller);
    join_all_spaces(controller);
    if std::env::var_os("FLAUDE_DEBUG_KEY").is_some() {
        controller.window.sidebar.set_window_key(true);
    }
    open_extra_tabs(controller);
    apply_statuses(controller);
    apply_rename(controller);
    activate_requested(controller);
    open_find(controller);
    quit_later();
    hover_later(controller);
    click_later(controller);
    move_later(controller);
    close_later(controller);
    detach_later(controller);
    reveal_later(controller);
    if let Some(row) = std::env::var("FLAUDE_DEBUG_HOVER")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        controller.window.sidebar.debug_hover_row(row);
    }
    if std::env::var_os("FLAUDE_DEBUG_COLLAPSE").is_some() {
        controller.window.toggle_sidebar();
    }
}
