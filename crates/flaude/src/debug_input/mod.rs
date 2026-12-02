//! In-process input driver for debug builds (SPEC §11.4).
//!
//! `FLAUDE_DEBUG_INPUT=<script file>` (set at launch) reads a script and feeds real
//! `NSEvent`s into the application's own event queue, one command per run-loop turn, each
//! scheduled as a one-shot deferred call (no polling timers). Mouse tracking loops, hit
//! testing, the responder chain, field editors, key equivalents and menu validation all
//! behave exactly as with a real user, without OS Accessibility permission and without
//! stealing the user's keyboard focus.
//!
//! # Script format (SPEC §11.4.2)
//!
//! One command per line; `#` starts a comment; arguments with spaces are double-quoted.
//! Coordinates are window points with the origin at the window's **top-left** (converted to
//! AppKit's bottom-left internally).
//!
//! | Command | Meaning |
//! |---|---|
//! | `wait <ms>` | pause before the next command |
//! | `click <x> <y> [count]` | left click (a `count` of 2 is a real double click) |
//! | `rightclick <x> <y>` | right click (opens the context menu) |
//! | `move <x> <y>` | move the mouse (drives hover and tracking areas) |
//! | `drag <x1> <y1> <x2> <y2>` | press, move, release |
//! | `key <chord>` | press and release a chord, e.g. `cmd+shift+r`, `return`, `escape` |
//! | `type <text>` | keyDown/keyUp per character |
//! | `click-row <row> [count]` | click the centre of sidebar row `row` (0-based) |
//! | `click-title <tab> [count]` | click the centre of tab `tab`'s title field |
//! | `menu-item "<Menu>" "<Item>"` | perform a main-menu item (`performActionForItemAtIndex:`, the same path as choosing it with the mouse) |
//! | `expect-title <tab> <text>` | assert tab `tab`'s resolved title |
//! | `rename-tab <tab> <text>` | give a tab a title (scripts need to tell tabs apart) |
//! | `expect-pinned <tab> <true\|false>` | assert a tab is pinned (§3.17.2) |
//! | `expect-tab-color <tab> <slot>` | assert a tab's palette slot (§3.16.2) |
//! | `expect-tab-order <title>…` | assert the visual order, pinned first (§3.17.2) |
//! | `expect-header-title <text>` | assert the header row above the terminal pane (§3.2.5); empty text asserts hidden |
//! | `expect-notice <text>` | assert the config-notice pill's text (§4.3.2b); empty text asserts hidden |
//! | `expect-cwd <tab> <path>` | assert a tab's stored working directory (it follows the shell's `cd`, §3.4.2) |
//! | `expect-surface-scheme <tab> <light\|dark>` | assert the colour scheme tab `tab`'s surface was given (§3.14.3: forced mode first, system only for System mode) |
//! | `expect-focus terminal\|field` | assert keyboard focus |
//! | `expect-close <row>` | assert the close button of `row` is showing (hover check) |
//! | `expect-tabs <n>` | assert the number of open tabs |
//! | `set-agent-kind <tab> <kind>` | put tab `tab` into an agent kind (`claude`, `codex`, `gemini`, `opencode`, `aider`, `amp`, `prime-agent`, `other`, `shell`) without starting a real agent |
//! | `expect-agent-kind <tab> <kind>` | assert the agent kind tab `tab` shows (§3.8.2) |
//! | `expect-sidebar shown\|hidden` | assert the sidebar's visibility |
//! | `open-url <url>` | handle the real `Action::OpenUrl` (a cmd-click's path, §4.4); fails when the open starts inside the call, which is the deferral proof |
//! | `mark-samples` / `expect-samples-since <min> <max>` | remember the Activity sampler count / assert how many samples ran since (SPEC §3.15.4d: none while the panel is closed) |
//! | `expect-delegation <installed\|missing>` | assert whether Claude Code's `CLAUDE.md` under the launch's HOME holds Flaude's orchestrator instructions block (SPEC §3.19.11) |
//! | `expect-hooks <installed\|missing>` | assert whether Claude Code's settings under the launch's HOME hold every Flaude hook (SPEC §3.8.5) |
//! | `expect-width <identifier> <points>` | assert a view's width (e.g. `sidebar`, SPEC §3.3.1) |
//! | `expect-open-url <count>` | assert how many link opens have started (the runner suppresses every launch: `FLAUDE_DEBUG_NO_OPEN=1` makes the open count itself instead of asking or opening) |
//! | `expect-opened <open\|reveal> <substring>` | assert the external-effect seam recorded a suppressed request of that kind whose target contains the substring (nothing really opened, revealed or beeped on the user's desktop) |
//! | `secure-input <tab> on\|off` | a program in tab `tab` asked for (or withdrew) secure keyboard input, through the SECURE_INPUT action path (§4.5) |
//! | `expect-secure-wanted <tab> on\|off` | assert tab `tab`'s secure-input request is still remembered (it survives tab switches, §4.5) |
//! | `expect-secure-input on\|off` | assert whether secure input is applied (under the driver the app is never frontmost, so it stays off) |
//! | `expect-find shown\|hidden` | assert the find pill's visibility (the active tab's search state, §6) |
//! | `expect-find-text <text>` | assert the find field's text (the empty string asserts no needle; a restored one proves a hidden search) |
//! | `expect-find-searches <count>` | assert how many debounced `search:` bindings ran; after Find closed none may run (a hidden search would be invisible) |
//! | `expect-menu-enabled <menu> <item> <true\|false>` | assert a main-menu item's enabled state after a validation pass (`NSMenu update`); titles are exact, e.g. `"Window" "Move Tab Up" false` |
//! | `agent-event <event>` | post one agent hook event for the active tab (the `agent.event` path, §7.5.3) |
//! | `expect-notify <count>` | assert how many notifications were posted (§7.7.2, from the debug record) |
//! | `expect-notify-delivered <count>` | assert how many notifications are still delivered (posted, not yet cleared: the tab became active, the app came back or the tab closed; the notifier's mirror of Notification Center) |
//! | `expect-badge <count>` | assert the Dock badge (§7.7.4: tabs that need input; no label is 0) |
//! | `expect-divider shown\|hidden` | assert the pinned-group divider is drawn (§3.17.2) |
//! | `expect-header-dot shown\|hidden` | assert the header's hue dot is drawn with the active tab's hue in the current theme (§3.16.3c), or hidden |
//! | `hover-row <row>` | hover `row` through the sidebar's own hover path (no key window needed), e.g. before `expect-close` |
//! | `expect-row-editable <row> <true\|false>` | assert whether `row`'s title field is in its rename state |
//! | `expect-banner <text>` | assert the exit banner's text (empty = no banner; a trailing `*` matches any ending) |
//! | `resize-window <width> <height>` | resize the main window (as a drag would) |
//! | `job-fake <id> running\|done\|failed\|lost` | write a fixture job folder under `$FLAUDE_JOBS_DIR` and open its worker tab through the real `tab.new` path (§3.19); `running` holds the job's flock until a later `job-fake` ends it |
//! | `expect-job-state <tab> <state>` | assert the job state the app computed for the tab's worker (§3.19.6: `pending\|running\|done\|failed\|lost`) |
//! | `expect-job-folder <id> present\|gone` | assert whether the job folder still exists (§3.19.7, the boot prune) |
//! | `expect-header-dot-before-title` | the header's hue dot ends just where the centred title text begins (it was re-placed after a resize) |
//! | `signal TERM\|HUP` | deliver the signal to this process: the signal source saves the session and exits (§8.1.1); ends the script like `quit`, and `# expect-state-tabs` checks what was saved |
//! | `quit` | end the script |
//!
//! Flaude extensions beyond the spec: `expect-close`, `expect-tabs`, `expect-sidebar`, the
//! Settings-window commands (`target-window`, `click-id`, `set-switch`, `set-segment`,
//! `select-popup`, `set-stepper`, `expect-switch`, `expect-config`, `expect-config-text`,
//! `expect-override-theme`, `expect-theme-bg`, `expect-appearance`, `expect-window`,
//! `expect-key-window`, `expect-main-window`, `expect-enabled`, `expect-row-height`,
//! `expect-frame`, `expect-visible`), `scroll <delta>` (precise scroll-wheel swipes,
//! positive = down; macOS 27 removed the NSEvent scroll constructor, so the event is built
//! from a CGEvent and delivered into the responder chain at the targeted window's content),
//! `activate [title]` (a real `CGEventPost` click into the main window's — or the titled
//! window's — title bar, which makes macOS activate the app; cooperative activation denies
//! background launches, and a session locked on idle denies it entirely, which is why
//! mouse-driving scripts SKIP when no key window can be had), `expect-samples <min> <max>`
//! (the Activity sampler's invocation count, SPEC §3.15.4d) and `expect-activity <field>
//! <min> <max>` (one value of the last Activity snapshot: `app.cpu`, `app.mem`,
//! `app.threads`, `tab<N>.cpu`, `tab<N>.mem`, `total.cpu`, `total.mem`; cpu is percent of
//! one core, mem is MB).
//!
//! `expect-close`, `expect-tabs` and `expect-sidebar` are Flaude extensions beyond
//! SPEC §11.4.2; the spec's optional `screenshot` is not implemented (see the task report).
//!
//! `expect-*` failures print `flaude-debug-input: FAIL: …` to stderr and make `quit` exit
//! non-zero (a clean run quits through the normal terminate path and exits 0). A summary is
//! also written to `$FLAUDE_DEBUG_INPUT_RESULT` when that variable is set, for the test
//! runner. Named keys: return, escape, tab, delete, forward-delete, space, left, right,
//! down, up, home, end, pageup, pagedown, help, f1–f12, plus single characters (US layout).
//!
//! Run `scripts/ui-test.sh <script.ui>` (or `make ui-test`) to use it; see `CLAUDE.md`.

use crate::controller::Controller;
use crate::controller::platform::defer_after;
use crate::theme;
use flaude_proto::AgentKind;
use objc2::Message;
use objc2_app_kit::{NSApplication, NSScreen, NSView};
use objc2_foundation::{NSPoint, NSPointInRect, NSSize, NSString};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

mod events;
mod script;

use events::Poster;
use flaude_ctl::jobs::lock::JobLock;
use flaude_ctl::jobs::root::jobs_root;
use flaude_ctl::jobs::state::Status;
use flaude_ctl::jobs::store::{self, JobPaths};
use script::{Command, Focus, JobFakeState};

/// The env var that names the script to play (SPEC §11.4).
pub const INPUT_SCRIPT_ENV: &str = "FLAUDE_DEBUG_INPUT";

/// Env var for the optional machine-readable result file (used by `scripts/ui-test.sh`).
pub const RESULT_PATH_ENV: &str = "FLAUDE_DEBUG_INPUT_RESULT";

/// Settle time before the first command: the window, tabs and terminal surfaces must exist.
const STARTUP_DELAY: Duration = Duration::from_millis(800);

/// Time between commands; one run-loop turn is not enough for animations to settle.
const COMMAND_GAP: Duration = Duration::from_millis(60);

struct Driver {
    controller: Rc<Controller>,
    commands: Vec<Command>,
    poster: Poster,
    failures: Cell<usize>,
    last_mouse: Cell<NSPoint>,
    /// The sampler count at the last `mark-samples`.
    sample_mark: Cell<u64>,
    /// The flocks `job-fake running` holds (the fake wrapper), one per job id. Dropping
    /// one releases the lock, which is what `job-fake lost` (the killed wrapper) means.
    job_locks: RefCell<HashMap<u64, JobLock>>,
}

/// Whether this launch is driven by the input driver (`FLAUDE_DEBUG_INPUT`). Driven
/// launches never activate the app (`FLAUDE_NO_ACTIVATE`), so checks that skip work while
/// the app is in the background ask this first (SPEC §3.15.2, the Activity panel).
pub fn is_driving() -> bool {
    std::env::var_os(INPUT_SCRIPT_ENV).is_some()
}

/// Start the driver if `FLAUDE_DEBUG_INPUT` names a readable, valid script.
pub fn start(controller: &Rc<Controller>) {
    let Some(path) = std::env::var_os(INPUT_SCRIPT_ENV) else {
        return;
    };
    let path = PathBuf::from(path);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!(
                "flaude-debug-input: cannot read {}: {error}",
                path.display()
            );
            return;
        }
    };
    let commands = match script::parse_script(&text) {
        Ok(commands) => commands,
        Err(error) => {
            eprintln!(
                "flaude-debug-input: {}:{}: {}",
                path.display(),
                error.line,
                error.message
            );
            return;
        }
    };
    if !matches!(commands.last(), Some(Command::Quit | Command::Signal(_))) {
        eprintln!("flaude-debug-input: warning: script does not end with quit");
    }
    // Scripts that drive the mouse need the app active with a key window. macOS cannot
    // grant either to a background-spawned app when the session is locked (the machine
    // locks immediately on idle here), so such a run is unwinnable: skip it instead of
    // failing. `scripts/ui-test.sh` maps result "skip" to exit 77.
    if text.contains("# needs: active-window") {
        let app = NSApplication::sharedApplication(controller.mtm);
        if !app.isActive() && app.keyWindow().is_none() {
            let reason = "the session cannot make the app key (locked screen or activation denied)";
            eprintln!("flaude-debug-input: SKIP ({reason})");
            if let Some(path) = std::env::var_os(RESULT_PATH_ENV) {
                let _ = std::fs::write(path, format!("skip ({reason})\n"));
            }
            Controller::shutdown();
            std::process::exit(77);
        }
    }
    let window = controller.window.window.windowNumber();
    let driver = Rc::new(Driver {
        controller: controller.clone(),
        commands,
        poster: Poster::new(controller.mtm, window),
        failures: Cell::new(0),
        last_mouse: Cell::new(window_centre(controller)),
        sample_mark: Cell::new(0),
        job_locks: RefCell::new(HashMap::new()),
    });
    driver.schedule(0, STARTUP_DELAY);
}

/// Create the fixture folder of a job when it does not exist yet: folder 0700 and a
/// meta.json with a fresh start time (what `flaude-ctl spawn` writes, SPEC §3.19.3).
fn ensure_fixture(paths: &JobPaths) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    if paths.folder.is_dir() {
        return Ok(());
    }
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&paths.folder)
        .map_err(|error| {
            format!(
                "job-fake: cannot create {}: {error}",
                paths.folder.display()
            )
        })?;
    let meta = serde_json::json!({
        "version": store::META_VERSION,
        "harness": "test",
        "cwd": "/tmp",
        "start_ms": store::now_ms(),
    });
    std::fs::write(paths.meta(), format!("{meta}"))
        .map_err(|error| format!("job-fake: cannot write the meta: {error}"))
}

fn window_centre(controller: &Controller) -> NSPoint {
    let frame = controller.window.window.contentView().map_or_else(
        || controller.window.window.frame(),
        |content| content.frame(),
    );
    NSPoint::new(frame.size.width / 2.0, frame.size.height / 2.0)
}

impl Driver {
    /// Run command `index` after `delay`, then carry on with the next one.
    fn schedule(self: &Rc<Self>, index: usize, delay: Duration) {
        let driver = self.clone();
        defer_after(delay, move || driver.step(index));
    }

    fn step(self: &Rc<Self>, index: usize) {
        let Some(command) = self.commands.get(index) else {
            return;
        };
        let next = index + 1;
        if let Command::Quit = command {
            self.quit();
            return;
        }
        if let Command::Signal(signal) = command {
            self.signal(*signal);
            return;
        }
        if let Command::Wait(ms) = command {
            self.schedule(next, Duration::from_millis(*ms));
            return;
        }
        if let Err(error) = self.execute(command) {
            self.fail(&format!("{command:?}: {error}"));
        }
        self.schedule(next, COMMAND_GAP);
    }

    /// A script point (origin top-left) as an AppKit window point (origin bottom-left).
    fn appkit_point(&self, x: f64, y: f64) -> NSPoint {
        let height = self.controller.window.window.contentView().map_or_else(
            || self.controller.window.window.frame().size.height,
            |content| content.frame().size.height,
        );
        NSPoint::new(x, height - y)
    }

    fn execute(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::Wait(_) | Command::Quit | Command::Signal(_) => Ok(()),
            Command::Click { .. }
            | Command::RightClick { .. }
            | Command::Move { .. }
            | Command::Drag { .. }
            | Command::Scroll { .. }
            | Command::Activate { .. } => self.execute_pointer(command),
            Command::Key(_)
            | Command::Type(_)
            | Command::ClickRow { .. }
            | Command::ClickTitle { .. }
            | Command::MenuItem { .. } => self.execute_keys(command),
            _ => self.execute_app_state(command),
        }
    }

    /// Commands that drive or inspect app state: the sidebar, agent status, the viewer,
    /// worker jobs and the rest of the Flaude extensions.
    fn execute_app_state(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::ExpectTitle { .. }
            | Command::RenameTab { .. }
            | Command::ExpectPinned { .. }
            | Command::ExpectTabColor { .. }
            | Command::ExpectTabOrder { .. }
            | Command::ExpectCwd { .. }
            | Command::ExpectCloseButton { .. }
            | Command::ExpectTabs(_) => self.execute_tab_expects(command),
            Command::ExpectHeaderTitle { .. }
            | Command::ExpectHooks { .. }
            | Command::ExpectDelegation { .. }
            | Command::ExpectNotice { .. }
            | Command::ExpectFocus(_)
            | Command::ExpectVisible { .. }
            | Command::ExpectSidebar(_) => self.execute_ui_expects(command),
            Command::SetAgentKind { .. } | Command::ExpectAgentKind { .. } => {
                self.execute_agent_kind(command)
            }
            Command::JobFake { .. }
            | Command::ExpectJobState { .. }
            | Command::ExpectJobFolder { .. } => self.execute_job_commands(command),
            Command::SubagentStart { .. }
            | Command::OpenSubagent { .. }
            | Command::ExpectViewer { .. }
            | Command::ExpectViewerText { .. } => self.execute_viewer_commands(command),
            Command::AgentEvent { .. }
            | Command::OpenUrl { .. }
            | Command::ExpectOpenUrl(_)
            | Command::ExpectOpened { .. }
            | Command::ExpectNotifications(_)
            | Command::ExpectDelivered(_)
            | Command::ExpectBadge(_) => self.execute_status_commands(command),
            Command::SecureInput { .. }
            | Command::ExpectSecureWanted { .. }
            | Command::ExpectSecureInput(_) => self.execute_secure_input(command),
            Command::ExpectDivider(_)
            | Command::ExpectHeaderDot(_)
            | Command::HoverRow(_)
            | Command::ExpectRowEditable { .. }
            | Command::ExpectBanner(_)
            | Command::ResizeWindow { .. }
            | Command::ExpectHeaderDotPlaced => {
                self.execute_window_state_commands(command);
                Ok(())
            }
            Command::ExpectFind(_)
            | Command::ExpectFindText(_)
            | Command::ExpectFindSearches(_)
            | Command::ExpectMenuEnabled { .. } => {
                self.execute_find_and_menu_expects(command);
                Ok(())
            }
            _ => self.execute_settings(command),
        }
    }

    /// Pointer commands (real mouse events, SPEC §11.4.2).
    fn execute_pointer(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::Click { x, y, count } => {
                let point = self.tracked_point(*x, *y);
                self.poster.click(point, *count);
                Ok(())
            }
            Command::RightClick { x, y } => {
                let point = self.tracked_point(*x, *y);
                self.poster.right_click(point);
                Ok(())
            }
            Command::Move { x, y } => {
                let point = self.tracked_point(*x, *y);
                self.poster.move_mouse(point);
                Ok(())
            }
            Command::Scroll { delta } => self.scroll_column(*delta),
            Command::Drag { x1, y1, x2, y2 } => {
                let from = self.appkit_point(*x1, *y1);
                let to = self.tracked_point(*x2, *y2);
                self.poster.drag(from, to);
                Ok(())
            }
            Command::Activate { title } => self.activate_window(title.as_deref()),
            _ => Err(unhandled(command, "execute_pointer")),
        }
    }

    /// Keyboard and row-target commands.
    fn execute_keys(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::Key(chord) => self.press(chord),
            Command::Type(text) => {
                self.type_text(text);
                Ok(())
            }
            Command::ClickRow { row, count } => self.click_row(*row, *count),
            Command::ClickTitle { tab, count } => self.click_title(*tab, *count),
            Command::MenuItem { menu, item } => self.perform_menu_item(menu, item),
            _ => Err(unhandled(command, "execute_keys")),
        }
    }

    /// Tab expectations and renames (SPEC §11.4.2 and the Flaude extensions).
    fn execute_tab_expects(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::ExpectTitle { tab, text } => self.expect_title(*tab, text),
            Command::RenameTab { tab, text } => self.rename_tab(*tab, text),
            Command::ExpectPinned { tab, pinned } => {
                self.expect_pinned(*tab, *pinned);
                Ok(())
            }
            Command::ExpectTabColor { tab, slot } => {
                self.expect_tab_color(*tab, *slot);
                Ok(())
            }
            Command::ExpectTabOrder { titles } => {
                self.expect_tab_order(titles);
                Ok(())
            }
            Command::ExpectCwd { tab, path } => {
                self.expect_cwd(*tab, path);
                Ok(())
            }
            Command::ExpectCloseButton { row } => {
                self.expect_close(*row);
                Ok(())
            }
            Command::ExpectTabs(count) => {
                self.expect_tabs(*count);
                Ok(())
            }
            _ => Err(unhandled(command, "execute_tab_expects")),
        }
    }

    /// Window-level expectations: the header, the hooks switch, the notice pill, focus,
    /// a control's visibility and the sidebar's state.
    fn execute_ui_expects(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::ExpectHeaderTitle { text } => self.expect_header_title(text),
            Command::ExpectHooks { installed } => {
                self.expect_hooks(*installed);
                Ok(())
            }
            Command::ExpectDelegation { installed } => {
                self.expect_delegation(*installed);
                Ok(())
            }
            Command::ExpectNotice { text } => self.expect_notice(text),
            Command::ExpectFocus(focus) => {
                self.expect_focus(*focus);
                Ok(())
            }
            Command::ExpectVisible { identifier } => self.expect_visible(identifier),
            Command::ExpectSidebar(state) => {
                self.expect_sidebar(*state);
                Ok(())
            }
            _ => Err(unhandled(command, "execute_ui_expects")),
        }
    }

    /// A tab's agent kind without starting a real agent (`set-agent-kind`, and its
    /// expectation), SPEC §3.8.2.
    fn execute_agent_kind(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::SetAgentKind { tab, kind } => self.set_agent_kind(*tab, *kind),
            Command::ExpectAgentKind { tab, kind } => {
                self.expect_agent_kind(*tab, *kind);
                Ok(())
            }
            _ => Err(unhandled(command, "execute_agent_kind")),
        }
    }

    /// The commands that talk to the controller directly: a hook event for the active tab
    /// (`agent-event`, built the way the control socket builds it — a typed `AgentEvent` with
    /// only the fields the app reads), the count of posted notifications (`expect-notify`,
    /// read from the debug record of SPEC §7.7.2), of notifications still delivered
    /// (`expect-notify-delivered`, the notifier's mirror of Notification Center) and the
    /// Dock badge and notifications (`agent-event`, `expect-notify`, `expect-badge`).
    fn execute_status_commands(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::AgentEvent { event } => self.post_agent_event(event),
            Command::OpenUrl { url } => self.open_url_action(url),
            Command::ExpectOpenUrl(count) => {
                self.expect_open_url(*count);
                Ok(())
            }
            Command::ExpectOpened { kind, needle } => {
                self.expect_opened(kind, needle);
                Ok(())
            }
            Command::ExpectNotifications(count) => {
                self.expect_notifications(*count);
                Ok(())
            }
            Command::ExpectDelivered(count) => {
                self.expect_delivered(*count);
                Ok(())
            }
            Command::ExpectBadge(count) => {
                self.expect_badge(*count);
                Ok(())
            }
            _ => Err(unhandled(command, "execute_status_commands")),
        }
    }

    /// Sidebar and window state: the pinned divider, the header hue dot, hover, a row's
    /// rename state, the exit banner and the window size.
    fn execute_window_state_commands(self: &Rc<Self>, command: &Command) {
        match command {
            Command::ExpectDivider(state) => {
                self.expect_divider(*state);
            }
            Command::ExpectHeaderDot(state) => {
                self.expect_header_dot(*state);
            }
            Command::ExpectHeaderDotPlaced => {
                self.expect_dot_placement();
            }
            Command::HoverRow(row) => {
                self.controller.window.sidebar.debug_hover_row(*row);
            }
            Command::ExpectRowEditable { row, editing } => {
                self.expect_row_editable(*row, *editing);
            }
            Command::ExpectBanner(text) => {
                self.expect_banner(text);
            }
            Command::ResizeWindow { width, height } => {
                let window = &self.controller.window.window;
                let mut frame = window.frame();
                frame.size = NSSize::new(*width, *height);
                window.setFrame_display(frame, true);
            }
            _ => self.fail(&unhandled(command, "execute_window_state_commands")),
        }
    }

    /// The find pill and menu-item expectations.
    fn execute_find_and_menu_expects(self: &Rc<Self>, command: &Command) {
        match command {
            Command::ExpectFind(state) => {
                self.expect_find(*state);
            }
            Command::ExpectFindText(text) => {
                self.expect_find_text(text);
            }
            Command::ExpectFindSearches(count) => {
                let ran = self.controller.debug_find_searches.get();
                if ran != *count {
                    self.fail(&format!("expect-find-searches {count}: {ran} searches ran"));
                }
            }
            Command::ExpectMenuEnabled {
                menu,
                item,
                enabled,
            } => {
                self.expect_menu_enabled(menu, item, *enabled);
            }
            _ => self.fail(&unhandled(command, "execute_find_and_menu_expects")),
        }
    }

    fn expect_divider(&self, state: script::WindowState) {
        let drawn = self.controller.window.sidebar.debug_has_divider();
        let want = matches!(state, script::WindowState::Shown);
        if drawn != want {
            let now = if drawn { "shown" } else { "hidden" };
            self.fail(&format!("expect-divider {state:?}: divider is {now}"));
        }
    }

    /// `expect-header-dot`: the dot is shown or hidden, and when shown it carries the active
    /// tab's hue in the current theme (a stale hue survives a theme change otherwise).
    fn expect_header_dot(&self, state: script::WindowState) {
        let dot = self.controller.window.header_dot();
        let want = matches!(state, script::WindowState::Shown);
        if dot.is_some() != want {
            let now = if dot.is_some() { "shown" } else { "hidden" };
            self.fail(&format!("expect-header-dot {state:?}: dot is {now}"));
            return;
        }
        let Some(dot) = dot else {
            return;
        };
        let hue = self.controller.active_hue();
        if Some(dot) != hue {
            self.fail(&format!(
                "expect-header-dot: dot shows {dot:?}, the active tab's hue is {hue:?}"
            ));
        }
    }

    /// The hue dot ends exactly where the centred title text begins (`place_dot`'s rule),
    /// so a resize that did not re-place it shows.
    fn expect_dot_placement(&self) {
        let (dot_x, text_x) = self.controller.window.header_dot_placement();
        let room = theme::TAB_DOT + theme::TAB_DOT_GAP;
        match dot_x {
            Some(dot_x) if (dot_x + room - text_x).abs() <= 1.0 => {}
            Some(dot_x) => self.fail(&format!(
                "expect-header-dot-before-title: dot ends at {}, the title starts at {text_x}",
                dot_x + room
            )),
            None => self.fail("expect-header-dot-before-title: the dot is hidden"),
        }
    }

    fn expect_row_editable(&self, row: usize, editing: bool) {
        let found = self.controller.window.sidebar.debug_row_editable(row);
        match found {
            Some(found) if found == editing => {}
            Some(found) => self.fail(&format!(
                "expect-row-editable {row}: editing is {found}, want {editing}"
            )),
            None => self.fail(&format!("expect-row-editable {row}: no cell")),
        }
    }

    /// A trailing `*` in the expected text matches any ending (an exit code is the
    /// system's to report); empty text asserts that no banner shows.
    fn expect_banner(&self, text: &str) {
        let shown = self.controller.window.banner_text();
        let prefix = text.strip_suffix('*');
        let matches = match (&shown, prefix) {
            (None, _) => text.is_empty(),
            (Some(shown), Some(prefix)) => shown.starts_with(prefix),
            (Some(shown), None) => shown == text,
        };
        if !matches {
            self.fail(&format!("expect-banner {text:?}: banner shows {shown:?}"));
        }
    }

    /// Secure-input commands: the request goes through the same path the SECURE_INPUT
    /// action takes; the remembered set and the applied state are read back (SPEC §4.5).
    fn execute_secure_input(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::SecureInput { tab, on } => {
                let found = self
                    .controller
                    .store
                    .read(|store| store.tabs().get(*tab).map(|tab| tab.id));
                let Some(id) = found else {
                    return Err(format!("secure-input {tab}: no such tab"));
                };
                self.controller.set_secure_input_wanted(id, Some(*on));
                Ok(())
            }
            Command::ExpectSecureWanted { tab, wanted } => {
                let found = self
                    .controller
                    .store
                    .read(|store| store.tabs().get(*tab).map(|tab| tab.id));
                let Some(id) = found else {
                    return Err(format!("expect-secure-wanted {tab}: no such tab"));
                };
                let has = self.controller.secure_wanted.borrow().contains(id);
                if has != *wanted {
                    self.fail(&format!(
                        "expect-secure-wanted {tab}: is {has}, want {wanted}"
                    ));
                }
                Ok(())
            }
            Command::ExpectSecureInput(on) => {
                let applied = self.controller.secure_applied.get();
                if applied != *on {
                    self.fail(&format!("expect-secure-input {on}: applied is {applied}"));
                }
                Ok(())
            }
            _ => Err(unhandled(command, "execute_secure_input")),
        }
    }

    /// `open-url <url>`: handle the real `Action::OpenUrl` (what a cmd-click on a link
    /// delivers). The open — and its confirm prompt for a non-web target — must start only
    /// after this call returned; an inline open fails the command (SPEC §4.4).
    fn open_url_action(self: &Rc<Self>, url: &str) -> Result<(), String> {
        use crate::controller::platform::open_url_started;
        use crate::ghostty::{Action, Target};
        let before = open_url_started();
        self.controller
            .handle_action(Target::App, Action::OpenUrl(url.to_string()));
        let started = open_url_started();
        if started != before {
            return Err(format!(
                "open-url: the open ran inside the action handler ({started} > {before})"
            ));
        }
        Ok(())
    }

    /// `expect-open-url <count>`: how many link opens have started. The runner
    /// (`scripts/ui-test.sh`) suppresses every launch by default
    /// (`FLAUDE_DEBUG_NO_OPEN=1`), which makes `open_url` count and record instead of
    /// asking (a modal nobody could answer) or opening a browser.
    fn expect_open_url(&self, count: usize) {
        let started = crate::controller::platform::open_url_started();
        if started != count {
            self.fail(&format!("expect-open-url {count}: {started} opens started"));
        }
    }

    /// `expect-opened <open|reveal> <substring>`: the external-effect seam recorded a
    /// suppressed request of `kind` whose target contains `substring`. The proof that a
    /// scripted click only asked for the effect — nothing really opened, revealed or
    /// beeped on the user's desktop.
    fn expect_opened(&self, kind: &str, needle: &str) {
        let recorded = crate::controller::platform::recorded_effects();
        let hit = recorded
            .iter()
            .any(|(recorded_kind, target)| recorded_kind == kind && target.contains(needle));
        if !hit {
            let seen: Vec<String> = recorded
                .iter()
                .map(|(recorded_kind, target)| format!("{recorded_kind} {target}"))
                .collect();
            self.fail(&format!(
                "expect-opened {kind} {needle:?}: nothing recorded (recorded: [{}])",
                seen.join("; ")
            ));
        }
    }

    /// `expect-menu-enabled <menu> <item> <true|false>`: the item's enabled state after a
    /// validation pass (`NSMenu update`), i.e. what the menu would grey out when opened.
    fn expect_menu_enabled(&self, menu: &str, item_title: &str, enabled: bool) {
        let app = NSApplication::sharedApplication(self.controller.mtm);
        let Some(bar) = app.mainMenu() else {
            self.fail("expect-menu-enabled: no main menu");
            return;
        };
        let Some(holder) = bar.itemWithTitle(&NSString::from_str(menu)) else {
            self.fail(&format!("expect-menu-enabled: no menu {menu:?}"));
            return;
        };
        let Some(submenu) = holder.submenu() else {
            self.fail(&format!("expect-menu-enabled: {menu:?} has no submenu"));
            return;
        };
        // A validation pass first: the flag is only refreshed when the menu is updated.
        submenu.update();
        let Some(item) = submenu.itemWithTitle(&NSString::from_str(item_title)) else {
            self.fail(&format!(
                "expect-menu-enabled: no item {item_title:?} in {menu:?}"
            ));
            return;
        };
        let is_enabled = item.isEnabled();
        if is_enabled != enabled {
            self.fail(&format!(
                "expect-menu-enabled {menu:?} / {item_title:?}: is {is_enabled}, want {enabled}"
            ));
        }
    }

    /// Assert the find pill's visibility (the active tab's search state, SPEC §6).
    fn expect_find(&self, state: script::WindowState) {
        let visible = self.controller.window.find_visible();
        let want = matches!(state, script::WindowState::Shown);
        if visible != want {
            let shown = if visible { "shown" } else { "hidden" };
            self.fail(&format!("expect-find: pill is {shown}, want {state:?}"));
        }
    }

    /// Assert the find field's text (empty = no needle; a restored needle would prove a
    /// hidden search was still running, SPEC §6).
    fn expect_find_text(&self, text: &str) {
        let shown = self.controller.window.find_field_text();
        if shown != text {
            self.fail(&format!("expect-find-text {text:?}: field shows {shown:?}"));
        }
    }

    /// `agent-event <event>`: one hook event for the active tab.
    fn post_agent_event(self: &Rc<Self>, event: &str) -> Result<(), String> {
        let Some(id) = self.controller.active_id() else {
            return Err("agent-event: no active tab".into());
        };
        let hook = serde_json::from_value::<flaude_proto::AgentEvent>(serde_json::json!({
            "tab_id": id.to_string(),
            "agent": "claude",
            "event": event,
        }))
        .map_err(|error| format!("agent-event {event}: {error}"))?;
        self.controller.on_agent_event(id, &hook);
        Ok(())
    }

    /// The sub-agent viewer commands (SPEC §3.18): start a sub-agent with a transcript path,
    /// open it as a click on its row would, and read what the panel shows.
    fn execute_viewer_commands(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::SubagentStart {
                id,
                kind,
                transcript,
            } => self.post_subagent_start(id, kind, transcript.as_deref()),
            Command::OpenSubagent { tab, index } => {
                let id = self
                    .controller
                    .store
                    .read(|store| store.tabs().get(*tab).map(|tab| tab.id))
                    .ok_or_else(|| format!("open-subagent {tab}: no such tab"))?;
                crate::controller::ui_open_subagent(id, *index);
                Ok(())
            }
            Command::ExpectViewer { shown } => {
                let is_shown = self.controller.window.viewer_visible();
                if is_shown != *shown {
                    self.fail(&format!("expect-viewer: shown is {is_shown}, want {shown}"));
                }
                Ok(())
            }
            Command::ExpectViewerText { text } => {
                let on_screen = self.controller.window.viewer.plain_text();
                let heading = self.controller.window.viewer.heading_text();
                if !on_screen.contains(text.as_str()) && !heading.contains(text.as_str()) {
                    self.fail(&format!(
                        "expect-viewer-text {text:?}: the panel shows {heading:?} / {on_screen:?}"
                    ));
                }
                Ok(())
            }
            _ => Err(unhandled(command, "execute_viewer_commands")),
        }
    }

    /// A `SubagentStart` for the active tab, through the same path real hooks take.
    fn post_subagent_start(
        self: &Rc<Self>,
        id: &str,
        kind: &str,
        transcript: Option<&str>,
    ) -> Result<(), String> {
        let Some(tab) = self.controller.active_id() else {
            return Err("subagent-start: no active tab".into());
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let transcript = transcript.map(|path| path.replacen("$HOME", &home, 1));
        let hook = serde_json::from_value::<flaude_proto::AgentEvent>(serde_json::json!({
            "tab_id": tab.to_string(),
            "agent": "claude",
            "event": "SubagentStart",
            "agent_id": id,
            "agent_type": kind,
            "transcript_path": transcript,
        }))
        .map_err(|error| format!("subagent-start: {error}"))?;
        self.controller.on_agent_event(tab, &hook);
        Ok(())
    }

    /// The Settings-window commands (`_ =>` arm above lands here).
    fn execute_settings(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::TargetWindow { .. }
            | Command::ClickId { .. }
            | Command::SetSwitch { .. }
            | Command::SetSegment { .. }
            | Command::SelectPopup { .. }
            | Command::SetStepper { .. } => self.execute_settings_actions(command),
            Command::ExpectConfig { .. }
            | Command::ExpectConfigText { .. }
            | Command::ExpectOverrideTheme { .. }
            | Command::ExpectThemeBg { .. }
            | Command::ExpectAppearance(_)
            | Command::ExpectSurfaceScheme { .. }
            | Command::ExpectSwitch { .. } => self.execute_settings_expects(command),
            Command::ExpectWindow { .. }
            | Command::ExpectKeyWindow { .. }
            | Command::ExpectMainWindow { .. }
            | Command::ExpectEnabled { .. }
            | Command::ExpectRowHeight { .. }
            | Command::ExpectFrame { .. }
            | Command::ExpectWidth { .. } => self.execute_window_expects(command),
            Command::ExpectSamples { .. }
            | Command::MarkSamples
            | Command::ExpectSamplesSince { .. }
            | Command::ExpectActivity { .. } => self.execute_activity_expects(command),
            _ => Err(unhandled(command, "execute_settings")),
        }
    }

    /// Settings-window controls driven through their action path (SPEC §11.4.2).
    fn execute_settings_actions(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::TargetWindow { title } => self.target_window(title),
            Command::ClickId { identifier } => self.click_id(identifier),
            Command::SetSwitch { identifier, state } => self.set_switch(identifier, *state),
            Command::SetSegment { identifier, index } => self.set_segment(identifier, *index),
            Command::SelectPopup { identifier, title } => self.select_popup(identifier, title),
            Command::SetStepper { identifier, value } => self.set_stepper(identifier, *value),
            _ => Err(unhandled(command, "execute_settings_actions")),
        }
    }

    /// Appearance and config expectations (SPEC §3.14.5, §4.3.2b).
    fn execute_settings_expects(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::ExpectConfig { key, value } => self.expect_config(key, value),
            Command::ExpectConfigText { contained } => self.expect_config_text(contained),
            Command::ExpectOverrideTheme { line } => self.expect_override_theme(line),
            Command::ExpectThemeBg { hex } => self.expect_theme_bg(hex),
            Command::ExpectSwitch { identifier, state } => self.expect_switch(identifier, *state),
            Command::ExpectAppearance(state) => {
                self.expect_appearance(*state);
                Ok(())
            }
            Command::ExpectSurfaceScheme { tab, dark } => self.expect_surface_scheme(*tab, *dark),
            _ => Err(unhandled(command, "execute_settings_expects")),
        }
    }

    /// Window-geometry and state expectations.
    fn execute_window_expects(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::ExpectWindow { title, state } => {
                self.expect_window(title, *state);
                Ok(())
            }
            Command::ExpectKeyWindow { title } => {
                self.expect_key_window(title);
                Ok(())
            }
            Command::ExpectMainWindow { title } => {
                self.expect_main_window(title);
                Ok(())
            }
            Command::ExpectEnabled {
                identifier,
                enabled,
            } => {
                self.expect_enabled(identifier, *enabled);
                Ok(())
            }
            Command::ExpectRowHeight { points } => {
                self.expect_row_height(*points);
                Ok(())
            }
            Command::ExpectFrame {
                identifier,
                x,
                y,
                w,
                h,
            } => self.expect_frame(identifier, *x, *y, *w, *h),
            Command::ExpectWidth { identifier, points } => self.expect_width(identifier, *points),
            _ => Err(unhandled(command, "execute_window_expects")),
        }
    }

    /// Activity-panel expectations (SPEC §3.15.4d).
    fn execute_activity_expects(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::ExpectSamples { min, max } => {
                self.expect_samples(*min, *max);
                Ok(())
            }
            Command::MarkSamples => {
                self.sample_mark.set(crate::activity::debug_sample_count());
                Ok(())
            }
            Command::ExpectSamplesSince { min, max } => {
                let since =
                    crate::activity::debug_sample_count().saturating_sub(self.sample_mark.get());
                if since < *min || since > *max {
                    self.fail(&format!(
                        "expect-samples-since: {since} sample(s) since the mark, want {min}..={max}"
                    ));
                }
                Ok(())
            }
            Command::ExpectActivity { field, min, max } => self.expect_activity(field, *min, *max),
            _ => Err(unhandled(command, "execute_activity_expects")),
        }
    }

    /// The sampler-invocation count is within the bounds (SPEC §3.15.4d: nothing samples
    /// while the panel is closed).
    fn expect_samples(&self, min: u64, max: u64) {
        let count = crate::activity::debug_sample_count();
        if count < min || count > max {
            self.fail(&format!(
                "expect-samples: sampler ran {count} time(s), want {min}..={max}"
            ));
        }
    }

    /// One numeric value of the last snapshot is within the bounds. Fields: `app.cpu`
    /// (percent of one core), `app.mem` (MB), `app.threads`, `tab<N>.cpu`, `tab<N>.mem`,
    /// `total.cpu`, `total.mem`.
    fn expect_activity(&self, field: &str, min: f64, max: f64) -> Result<(), String> {
        let Some(snapshot) = crate::activity::debug_last_snapshot() else {
            return Err("expect-activity: no snapshot yet (is the panel open?)".to_string());
        };
        let Some(value) = activity_value(&snapshot, field) else {
            return Err(format!(
                "expect-activity {field}: unreadable (dash) or unknown field"
            ));
        };
        if value < min || value > max {
            self.fail(&format!(
                "expect-activity {field}: is {value:.2}, want {min}..={max}"
            ));
        }
        Ok(())
    }

    fn press(&self, chord: &script::Chord) -> Result<(), String> {
        if !events::chord_is_pressable(chord) {
            return Err(format!("no key code for {chord:?} (use `type`)"));
        }
        self.poster.key(chord, self.last_mouse.get());
        Ok(())
    }

    fn type_text(&self, text: &str) {
        let point = self.last_mouse.get();
        for c in text.chars() {
            self.poster.character(c, point);
        }
    }

    fn click_row(&self, row: usize, count: usize) -> Result<(), String> {
        let point = self.row_point(row)?;
        self.remember_mouse(point);
        self.poster.click(point, count);
        Ok(())
    }

    fn click_title(&self, tab: usize, count: usize) -> Result<(), String> {
        let point = self.title_point(tab)?;
        self.remember_mouse(point);
        self.poster.click(point, count);
        Ok(())
    }

    /// A script point (top-left origin) converted, remembered as the mouse position, and
    /// returned as an AppKit point.
    fn tracked_point(&self, x: f64, y: f64) -> NSPoint {
        let point = self.appkit_point(x, y);
        self.remember_mouse(point);
        point
    }

    fn remember_mouse(&self, point: NSPoint) {
        self.last_mouse.set(point);
    }

    fn row_point(&self, row: usize) -> Result<NSPoint, String> {
        self.controller
            .window
            .sidebar
            .debug_row_point(row)
            .ok_or_else(|| format!("click-row {row}: no such row"))
    }

    fn title_point(&self, tab: usize) -> Result<NSPoint, String> {
        self.controller
            .window
            .sidebar
            .debug_title_point(tab)
            .ok_or_else(|| format!("click-title {tab}: no such tab row"))
    }

    /// Every tab title joined with `, ` (the context an `expect-title` failure prints).
    fn all_titles(&self) -> String {
        self.controller.store.read(|store| {
            store
                .tabs()
                .iter()
                .map(|tab| tab.title().into_owned())
                .collect::<Vec<_>>()
                .join(", ")
        })
    }

    fn expect_title(&self, tab: usize, text: &str) -> Result<(), String> {
        let title = self
            .controller
            .store
            .read(|store| store.tabs().get(tab).map(|tab| tab.title().into_owned()));
        let Some(title) = title else {
            return Err(format!("expect-title {tab}: no such tab"));
        };
        if title != text {
            let all = self.all_titles();
            self.fail(&format!(
                "expect-title {tab}: is \"{title}\", want \"{text}\" [all: {all}]"
            ));
        }
        Ok(())
    }

    /// The stored working directory of tab `tab` (it follows the shell's `cd`, SPEC
    /// §3.4.2).
    fn expect_cwd(&self, tab: usize, path: &str) {
        let found = self.controller.store.read(|store| {
            store
                .tabs()
                .get(tab)
                .map(|tab| tab.cwd.display().to_string())
        });
        match found {
            Some(found) if found == path => {}
            Some(found) => self.fail(&format!("expect-cwd {tab}: is {found}, want {path}")),
            None => self.fail(&format!("expect-cwd {tab}: no such tab")),
        }
    }

    /// Give a tab a title through the store (the driver has no key window to type into).
    fn rename_tab(&self, tab: usize, text: &str) -> Result<(), String> {
        let id = self
            .controller
            .store
            .read(|store| store.tabs().get(tab).map(|tab| tab.id));
        let Some(id) = id else {
            return Err(format!("rename-tab {tab}: no such tab"));
        };
        self.controller.store.update(|store| store.rename(id, text));
        Ok(())
    }

    /// `set-agent-kind <tab> <kind>`: one `SessionStart` hook event naming the kind, the
    /// same path a real agent's hooks take (so process detection leaves it alone).
    fn set_agent_kind(&self, tab: usize, kind: AgentKind) -> Result<(), String> {
        let found = self
            .controller
            .store
            .read(|store| store.tabs().get(tab).map(|tab| tab.id));
        let Some(id) = found else {
            return Err(format!("set-agent-kind {tab}: no such tab"));
        };
        let event = serde_json::from_value::<flaude_proto::AgentEvent>(serde_json::json!({
            "tab_id": id.to_string(),
            "agent": kind.name(),
            "event": "SessionStart",
            "source": "startup",
        }))
        .map_err(|error| format!("set-agent-kind {tab}: {error}"))?;
        self.controller.on_agent_event(id, &event);
        Ok(())
    }

    fn expect_agent_kind(&self, tab: usize, kind: AgentKind) {
        let found = self
            .controller
            .store
            .read(|store| store.tabs().get(tab).map(|tab| tab.agent.kind));
        match found {
            Some(found) if found == kind => {}
            Some(found) => self.fail(&format!(
                "expect-agent-kind {tab}: is {}, want {}",
                found.name(),
                kind.name()
            )),
            None => self.fail(&format!("expect-agent-kind {tab}: no such tab")),
        }
    }

    /// Worker-job fixtures and expectations (SPEC §3.19): the fixture folder under
    /// `$FLAUDE_JOBS_DIR` stands in for what `flaude-ctl spawn` and the wrapper write,
    /// and every state change reaches the app through a real path — the tab through the
    /// control socket, `done`/`failed` through the watched `status` file, `lost` through
    /// the child-ended report (a released flock raises no file event).
    fn execute_job_commands(self: &Rc<Self>, command: &Command) -> Result<(), String> {
        match command {
            Command::JobFake { id, state } => self.job_fake(*id, *state),
            Command::ExpectJobState { tab, state } => {
                self.expect_job_state(*tab, *state);
                Ok(())
            }
            Command::ExpectJobFolder { id, present } => {
                self.expect_job_folder(*id, *present);
                Ok(())
            }
            _ => Err(unhandled(command, "execute_job_commands")),
        }
    }

    fn job_fake(&self, id: u64, state: JobFakeState) -> Result<(), String> {
        let root = jobs_root().map_err(|error| format!("job-fake: no jobs directory ({error})"))?;
        let paths = JobPaths::new(&root, id);
        ensure_fixture(&paths)?;
        match state {
            JobFakeState::Running => self.hold_job_lock(id, &paths),
            JobFakeState::Done | JobFakeState::Failed => self.finish_job(id, &paths, state),
            // Refused at parse time; the arm keeps the match total.
            JobFakeState::Pending => {
                return Err(format!("job-fake {id}: pending is only ever computed"));
            }
            JobFakeState::Lost => self.lose_job(id, &paths),
        }?;
        if self.job_tab(id).is_none() {
            self.open_job_tab(id);
        }
        if state == JobFakeState::Lost
            && let Some(tab) = self.job_tab(id)
        {
            self.controller.job_child_ended(tab);
        }
        Ok(())
    }

    fn expect_job_state(&self, tab: usize, state: JobFakeState) {
        let found = self.controller.store.read(|store| {
            store
                .tabs()
                .get(tab)
                .and_then(|tab| tab.job_state.map(|state| state.name().to_string()))
        });
        match found {
            Some(found) if found == state.name() => {}
            Some(found) => self.fail(&format!(
                "expect-job-state {tab}: is {found}, want {}",
                state.name()
            )),
            None => self.fail(&format!(
                "expect-job-state {tab}: the tab has no job state yet (want {})",
                state.name()
            )),
        }
    }

    fn expect_job_folder(&self, id: u64, present: bool) {
        let folder = jobs_root().ok().map(|root| JobPaths::new(&root, id).folder);
        let exists = folder.is_some_and(|folder| folder.is_dir());
        if exists == present {
            return;
        }
        let found = if exists { "present" } else { "gone" };
        let want = if present { "present" } else { "gone" };
        self.fail(&format!("expect-job-folder {id}: is {found}, want {want}"));
    }

    /// The live tab that runs job `id`, if any.
    fn job_tab(&self, id: u64) -> Option<crate::tabs::TabId> {
        self.controller.store.read(|store| {
            store
                .tabs()
                .iter()
                .find(|tab| tab.job == Some(id))
                .map(|tab| tab.id)
        })
    }

    /// Take the job's flock and hold it (the fake wrapper). The lock file's creation is
    /// the durable "ever taken" fact (SPEC §3.19.4c).
    fn hold_job_lock(&self, id: u64, paths: &JobPaths) -> Result<(), String> {
        if self.job_locks.borrow().contains_key(&id) {
            return Err(format!("job-fake {id}: this driver already holds the lock"));
        }
        let taken =
            JobLock::take(&paths.lock()).map_err(|error| format!("job-fake {id}: {error}"))?;
        let Some(lock) = taken else {
            return Err(format!("job-fake {id}: the lock is already held"));
        };
        self.job_locks.borrow_mut().insert(id, lock);
        Ok(())
    }

    /// End the fixture the way a finished wrapper does: the lock goes (the process exited)
    /// and `status` is written once through `flaude-ctl`'s own writer (SPEC §3.19.4b).
    fn finish_job(&self, id: u64, paths: &JobPaths, state: JobFakeState) -> Result<(), String> {
        self.job_locks.borrow_mut().remove(&id);
        let status = match state {
            JobFakeState::Done => Status::Done(0),
            JobFakeState::Failed => Status::Failed(1),
            JobFakeState::Pending | JobFakeState::Running | JobFakeState::Lost => {
                return Err(format!("job-fake {id}: {state:?} is not a finished state"));
            }
        };
        store::write_status(paths, status).map_err(|error| format!("job-fake {id}: {error}"))
    }

    /// Make the job read as lost (SPEC §3.19.4c): the wrapper is gone (the held flock, if
    /// the driver held one, is released) and no `status` exists, but its `lock` file marks
    /// the lock as once taken.
    fn lose_job(&self, id: u64, paths: &JobPaths) -> Result<(), String> {
        if self.job_locks.borrow_mut().remove(&id).is_none() {
            let taken =
                JobLock::take(&paths.lock()).map_err(|error| format!("job-fake {id}: {error}"))?;
            drop(taken);
        }
        Ok(())
    }

    /// Open the worker tab for job `id` through the real `tab.new` request path: a socket
    /// client call to this app's own control socket, exactly what `flaude-ctl spawn`
    /// sends (SPEC §3.19.4a). The answer arrives between driver steps, so the script
    /// waits before asserting on the tab.
    fn open_job_tab(&self, id: u64) {
        let socket = self
            .controller
            .ipc
            .borrow()
            .as_ref()
            .map(|ipc| ipc.socket_path().to_path_buf());
        let Some(socket) = socket else {
            self.fail("job-fake: the control socket is not running");
            return;
        };
        let parent = self
            .controller
            .store
            .read(|store| store.tabs().first().map(|tab| tab.id.to_string()));
        let Some(parent) = parent else {
            self.fail("job-fake: no tab to nest the worker under");
            return;
        };
        std::thread::spawn(move || {
            let request = flaude_proto::Request::TabNew(flaude_proto::protocol::TabNewParams {
                cwd: None,
                title: Some(format!("worker {id}")),
                parent_tab_id: Some(parent),
                run: Some(format!("flaude-ctl run-job {id}")),
            });
            let opened = flaude_proto::Client::connect(&socket, std::time::Duration::from_secs(5))
                .and_then(|mut client| client.call(request));
            if let Err(error) = opened {
                tracing::error!("job-fake: the tab.new request failed: {error}");
            }
        });
    }

    fn expect_pinned(&self, tab: usize, pinned: bool) {
        let found = self
            .controller
            .store
            .read(|store| store.tabs().get(tab).map(|tab| tab.pinned));
        match found {
            Some(found) if found == pinned => {}
            Some(found) => self.fail(&format!("expect-pinned {tab}: is {found}, want {pinned}")),
            None => self.fail(&format!("expect-pinned {tab}: no such tab")),
        }
    }

    fn expect_tab_color(&self, tab: usize, slot: u8) {
        let found = self
            .controller
            .store
            .read(|store| store.tabs().get(tab).map(|tab| tab.color.slot));
        match found {
            Some(found) if found == slot => {}
            Some(found) => self.fail(&format!("expect-tab-color {tab}: is {found}, want {slot}")),
            None => self.fail(&format!("expect-tab-color {tab}: no such tab")),
        }
    }

    /// The tabs in their visual order, pinned first (SPEC §3.17.2).
    fn expect_tab_order(&self, titles: &[String]) {
        let found: Vec<String> = self.controller.store.read(|store| {
            store
                .tabs()
                .iter()
                .map(|tab| tab.title().into_owned())
                .collect()
        });
        if found != titles {
            self.fail(&format!("expect-tab-order: is {found:?}, want {titles:?}"));
        }
    }

    fn expect_focus(&self, focus: Focus) {
        match focus {
            Focus::Terminal => {
                let focused = self
                    .controller
                    .active_runtime()
                    .is_some_and(|runtime| runtime.view().is_first_responder_in_window());
                if !focused {
                    self.fail("expect-focus terminal: focus is not on the terminal");
                }
            }
            Focus::Field => {
                if !self.controller.window.sidebar.debug_focus_is_field() {
                    self.fail("expect-focus field: the rename field does not have focus");
                }
            }
        }
    }

    fn expect_close(&self, row: usize) {
        if !self.controller.window.sidebar.debug_close_visible(row) {
            self.fail(&format!("expect-close {row}: close button not showing"));
        }
    }

    /// Scroll the Settings column by delivering the scroll-wheel event into the responder
    /// chain at the column view: the view's default handling forwards to its enclosing
    /// clip view, so the scroll view scrolls for real. Sending the event through the
    /// window (`NSWindow.sendEvent:`) does not work — the CGEvent route leaves the event
    /// without a resolved window object, and the window drops it before any view sees it.
    fn scroll_column(&self, delta: f64) -> Result<(), String> {
        let Some(view) = find_by_identifier(self.controller.mtm, "settings.window") else {
            return Err("scroll: the settings column is not on screen".into());
        };
        if let Some(window) = view.window() {
            self.poster.set_window(window.windowNumber());
        }
        let Some(event) = self.poster.scroll_event(self.last_mouse.get(), delta) else {
            return Err("scroll: could not build the scroll event".into());
        };
        view.enclosingScrollView()
            .ok_or("scroll: the column has no scroll view")?;
        view.scrollWheel(event.as_ref());
        Ok(())
    }

    /// A real click into a window's title bar, which makes macOS activate the app
    /// (cooperative activation denies background `activateIgnoringOtherApps`).
    fn activate_window(&self, title: Option<&str>) -> Result<(), String> {
        let window = match title {
            Some(title) => window_titled(self.controller.mtm, title)
                .ok_or_else(|| format!("activate: no window titled {title:?}"))?,
            None => window_with_identifier(self.controller.mtm, "main.window")
                .ok_or("activate: the main window is not on screen")?,
        };
        self.poster.set_window(window.windowNumber());
        // The click point sits in the title bar, clear of the traffic lights, in CG global
        // top-left coordinates (converted from the window frame).
        let frame = window.frame();
        let screen_height = NSScreen::mainScreen(self.controller.mtm)
            .map_or(frame.origin.y + frame.size.height, |screen| {
                screen.frame().size.height
            });
        let cg_x = frame.origin.x + 110.0;
        let cg_y = screen_height - (frame.origin.y + frame.size.height) + 12.0;
        self.poster.activate_click(cg_x, cg_y);
        Ok(())
    }

    /// The control's centre lies inside its window's visible content (a real click could
    /// land on it), mirroring where `click-id` decides to post instead of firing actions.
    fn expect_visible(&self, identifier: &str) -> Result<(), String> {
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("expect-visible: no view with identifier {identifier:?}"))?;
        let Some(window) = view.window() else {
            return Err(format!("expect-visible: {identifier} has no window"));
        };
        let bounds = view.bounds();
        let centre = NSPoint::new(
            bounds.origin.x + bounds.size.width / 2.0,
            bounds.origin.y + bounds.size.height / 2.0,
        );
        let point = view.convertPoint_toView(centre, None);
        let content_frame = window
            .contentView()
            .map(|content| content.frame())
            .unwrap_or_default();
        if NSPointInRect(point, content_frame) {
            return Ok(());
        }
        Err(format!(
            "expect-visible {identifier}: centre {point:?} is outside the visible content {content_frame:?}"
        ))
    }

    fn expect_tabs(&self, count: usize) {
        let tabs = self.controller.store.read(|store| store.tabs().len());
        if tabs != count {
            self.fail(&format!("expect-tabs {count}: {tabs} open"));
        }
    }

    /// The debug record of posted notifications (SPEC §7.7.2) holds exactly `count` entries.
    fn expect_notifications(&self, count: usize) {
        let posted = self.controller.debug_notifications.borrow().len();
        if posted != count {
            self.fail(&format!("expect-notify {count}: {posted} posted"));
        }
    }

    /// Notifications still delivered (posted and not yet cleared: the tab became active, the
    /// app came back, or the tab was closed).
    fn expect_delivered(&self, count: usize) {
        let delivered = self.controller.notifier.delivered();
        if delivered != count {
            self.fail(&format!(
                "expect-notify-delivered {count}: {delivered} delivered"
            ));
        }
    }

    /// The Dock badge shows `count` (SPEC §7.7.4; an absent label is 0).
    fn expect_badge(&self, count: usize) {
        let label = NSApplication::sharedApplication(self.controller.mtm)
            .dockTile()
            .badgeLabel()
            .map(|label| label.to_string())
            .unwrap_or_default();
        let shown = if label.is_empty() {
            0
        } else {
            label.parse().unwrap_or(usize::MAX)
        };
        if shown != count {
            self.fail(&format!("expect-badge {count}: badge shows {label:?}"));
        }
    }

    fn expect_sidebar(&self, state: script::SidebarState) {
        let hidden = self.controller.window.sidebar_collapsed();
        let want_hidden = matches!(state, script::SidebarState::Hidden);
        if hidden != want_hidden {
            let now = if hidden { "hidden" } else { "shown" };
            self.fail(&format!("expect-sidebar: sidebar is {now}"));
        }
    }

    /// Perform a main-menu item by title pair, the same path as choosing it with the mouse.
    fn perform_menu_item(&self, menu_title: &str, item_title: &str) -> Result<(), String> {
        let app = NSApplication::sharedApplication(self.controller.mtm);
        let bar = app.mainMenu().ok_or("no main menu")?;
        let menu_name = NSString::from_str(menu_title);
        let submenu = bar
            .itemArray()
            .iter()
            .filter_map(|holder| holder.submenu())
            .find(|menu| menu.title() == menu_name)
            .ok_or_else(|| format!("no menu named {menu_title:?}"))?;
        let item_name = NSString::from_str(item_title);
        let item = submenu
            .itemArray()
            .iter()
            .find(|item| item.title() == item_name);
        let Some(item) = item else {
            return Err(format!("no item {item_title:?} in menu {menu_title:?}"));
        };
        // A real click runs the menu's validation first; do the same, then refuse an item
        // the user could not choose (performActionForItem would run it regardless).
        submenu.update();
        if !item.isEnabled() {
            return Err(format!("item {item_title:?} is disabled"));
        }
        let index = submenu.indexOfItem(&item);
        if index < 0 {
            return Err(format!("item {item_title:?} is not in menu {menu_title:?}"));
        }
        // SAFETY: plain AppKit call with a validated index.
        submenu.performActionForItemAtIndex(index);
        Ok(())
    }

    /// Point later raw clicks at the window titled `title` (`click-id` retargets itself).
    fn target_window(&self, title: &str) -> Result<(), String> {
        let window = window_titled(self.controller.mtm, title)
            .ok_or_else(|| format!("target-window: no window titled {title:?}"))?;
        self.poster.set_window(window.windowNumber());
        Ok(())
    }

    /// A real click in the middle of the control with this accessibility identifier. A
    /// control scrolled out of its window's visible content (the Settings column scrolls
    /// on short screens) cannot take a real click, so it is driven through its own action
    /// path — the same target/action a landed click would end in.
    fn click_id(&self, identifier: &str) -> Result<(), String> {
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("click-id: no view with identifier {identifier:?}"))?;
        let Some(window) = view.window() else {
            return Err(format!("click-id: {identifier} has no window"));
        };
        let bounds = view.bounds();
        let centre = NSPoint::new(
            bounds.origin.x + bounds.size.width / 2.0,
            bounds.origin.y + bounds.size.height / 2.0,
        );
        let point = view.convertPoint_toView(centre, None);
        let visible_height = window
            .contentView()
            .map_or(0.0, |content| content.frame().size.height);
        let in_view = point.y >= 0.0 && point.y <= visible_height;
        if in_view {
            self.poster.set_window(window.windowNumber());
            self.remember_mouse(point);
            self.poster.click(point, 1);
            return Ok(());
        }
        use objc2_app_kit::NSControl;
        let control = view
            .downcast_ref::<NSControl>()
            .ok_or_else(|| format!("click-id: {identifier} is not a control"))?;
        fire_action(control);
        Ok(())
    }

    /// Flip a switch through its own action path (state set, then the action sent), which
    /// needs no key window the way a real click does.
    fn set_switch(&self, identifier: &str, state: script::SwitchState) -> Result<(), String> {
        use objc2_app_kit::NSControl;
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("set-switch: no view with identifier {identifier:?}"))?;
        let switch = view
            .downcast_ref::<NSControl>()
            .ok_or_else(|| format!("set-switch: {identifier} is not a control"))?;
        // NSSwitch sits under NSControl in this SDK (not NSButton): on = intValue 1.
        let wanted = if matches!(state, script::SwitchState::On) {
            1
        } else {
            0
        };
        switch.setIntValue(wanted);
        fire_action(switch);
        Ok(())
    }

    /// `expect-switch`: the control's own state (a failed write must put it back).
    fn expect_switch(&self, identifier: &str, state: script::SwitchState) -> Result<(), String> {
        use objc2_app_kit::NSControl;
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("expect-switch: no view with identifier {identifier:?}"))?;
        let switch = view
            .downcast_ref::<NSControl>()
            .ok_or_else(|| format!("expect-switch: {identifier} is not a control"))?;
        let on = switch.intValue() == 1;
        if on != matches!(state, script::SwitchState::On) {
            let shown = if on { "on" } else { "off" };
            self.fail(&format!("expect-switch {identifier}: switch is {shown}"));
        }
        Ok(())
    }

    /// Set a stepper's value through its own action path (the same target/action a
    /// landed click on its up or down segment would end in).
    fn set_stepper(&self, identifier: &str, value: f64) -> Result<(), String> {
        use objc2_app_kit::NSControl;
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("set-stepper: no view with identifier {identifier:?}"))?;
        let stepper = view
            .downcast_ref::<NSControl>()
            .ok_or_else(|| format!("set-stepper: {identifier} is not a control"))?;
        stepper.setDoubleValue(value);
        fire_action(stepper);
        Ok(())
    }

    /// Select a segment of a segmented control by clicking the selected segment.
    fn set_segment(&self, identifier: &str, index: usize) -> Result<(), String> {
        use objc2_app_kit::NSSegmentedControl;
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("set-segment: no view with identifier {identifier:?}"))?;
        let segment = view
            .downcast_ref::<NSSegmentedControl>()
            .ok_or_else(|| format!("set-segment: {identifier} is not a segmented control"))?;
        let count = segment.segmentCount();
        if index as isize >= count {
            return Err(format!(
                "set-segment: index {index} out of range (0..{count})"
            ));
        }
        segment.setSelectedSegment(index as isize);
        // SAFETY: plain AppKit call on a valid control with no sender.
        unsafe { segment.performClick(None) };
        Ok(())
    }

    /// Choose a pop-up item by title through the control's own action path.
    fn select_popup(&self, identifier: &str, title: &str) -> Result<(), String> {
        use objc2_app_kit::NSPopUpButton;
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("select-popup: no view with identifier {identifier:?}"))?;
        let popup = view
            .downcast_ref::<NSPopUpButton>()
            .ok_or_else(|| format!("select-popup: {identifier} is not a pop-up button"))?;
        let wanted = NSString::from_str(title);
        if popup.itemWithTitle(&wanted).is_none() {
            return Err(format!("select-popup: no item {title:?} in {identifier}"));
        }
        popup.selectItemWithTitle(&wanted);
        fire_action(popup);
        Ok(())
    }

    /// Assert a dotted key in the temp `config.toml` equals a value (strings unquoted).
    fn expect_config(&self, key: &str, value: &str) -> Result<(), String> {
        let path = crate::config::Config::path();
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("expect-config: {}: {error}", path.display()))?;
        let parsed: toml::Value = toml::from_str(&text)
            .map_err(|error| format!("expect-config: invalid TOML: {error}"))?;
        let found = lookup(&parsed, key);
        let Some(found) = found else {
            return Err(format!("expect-config {key}: key missing"));
        };
        if found != value {
            return Err(format!("expect-config {key}: is {found:?}, want {value:?}"));
        }
        Ok(())
    }

    /// Assert the raw config bytes contain `contained` (used for invalid files).
    fn expect_config_text(&self, contained: &str) -> Result<(), String> {
        let path = crate::config::Config::path();
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("expect-config-text: {}: {error}", path.display()))?;
        if !text.contains(contained) {
            return Err(format!(
                "expect-config-text: {contained:?} not in {}",
                path.display()
            ));
        }
        Ok(())
    }

    /// Assert the final Ghostty override file holds this theme line (`none` = no line).
    fn expect_override_theme(&self, line: &str) -> Result<(), String> {
        let Some(path) = crate::ghostty::override_file_path() else {
            return Err("expect-override-theme: no override path".to_string());
        };
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let wanted = if line == "none" {
            None
        } else {
            Some(line.to_string())
        };
        let found = text
            .lines()
            .find(|l| l.starts_with("theme ="))
            .map(str::to_string);
        if found.as_deref() != wanted.as_deref() {
            return Err(format!(
                "expect-override-theme: override is {found:?}, want {wanted:?} (file: {text:?})"
            ));
        }
        Ok(())
    }

    /// Assert the header row above the terminal pane (SPEC §3.2.5). The empty string
    /// asserts the title is hidden.
    fn expect_header_title(&self, text: &str) -> Result<(), String> {
        let found = self.controller.window.header_title_text();
        match (text.is_empty(), found.as_deref()) {
            (true, None) => Ok(()),
            (true, Some(shown)) => Err(format!(
                "expect-header-title: header shows {shown:?}, want hidden"
            )),
            (false, Some(shown)) if shown == text => Ok(()),
            (false, found) => Err(format!(
                "expect-header-title: header is {found:?}, want {text:?}"
            )),
        }
    }

    /// Assert the resolved terminal background token (the theme really recomputed).
    fn expect_theme_bg(&self, hex: &str) -> Result<(), String> {
        let bg = crate::theme::current().surface_terminal;
        let found = format!(
            "#{:02x}{:02x}{:02x}",
            (bg.r * 255.0).round() as u8,
            (bg.g * 255.0).round() as u8,
            (bg.b * 255.0).round() as u8
        );
        if found != hex {
            return Err(format!("expect-theme-bg: is {found}, want {hex}"));
        }
        Ok(())
    }

    /// Assert the config-notice pill (SPEC §4.3.2b): the text it shows, or hidden when
    /// the expectation is the empty string.
    fn expect_notice(&self, text: &str) -> Result<(), String> {
        let found = self.controller.window.notice_text();
        match (text.is_empty(), found.as_deref()) {
            (true, None) => Ok(()),
            (true, Some(shown)) => Err(format!(
                "expect-notice: notice shows {shown:?}, want hidden"
            )),
            (false, Some(shown)) if shown == text => Ok(()),
            (false, found) => Err(format!("expect-notice: notice is {found:?}, want {text:?}")),
        }
    }

    /// Assert the colour scheme a tab's surface was given (SPEC §3.14.3: the scheme the
    /// app is running under — forced mode first — not the raw system choice).
    fn expect_surface_scheme(&self, tab: usize, dark: bool) -> Result<(), String> {
        let id = self
            .controller
            .store
            .read(|store| store.tabs().get(tab).map(|tab| tab.id));
        let Some(id) = id else {
            return Err(format!("expect-surface-scheme {tab}: no such tab"));
        };
        let found = self
            .controller
            .runtime(id)
            .and_then(|runtime| runtime.color_scheme_is_dark());
        let Some(found) = found else {
            return Err(format!("expect-surface-scheme {tab}: surface is gone"));
        };
        if found != dark {
            let is = if found { "dark" } else { "light" };
            let want = if dark { "dark" } else { "light" };
            self.fail(&format!(
                "expect-surface-scheme {tab}: surface is {is}, want {want}"
            ));
        }
        Ok(())
    }

    /// Assert the app-level appearance (nil = system).
    fn expect_appearance(&self, state: script::AppearanceState) {
        use objc2_app_kit::NSAppearance;
        use objc2_foundation::NSArray;
        let app = NSApplication::sharedApplication(self.controller.mtm);
        let names = NSArray::from_slice(&[
            &*NSString::from_str("NSAppearanceNameAqua"),
            &*NSString::from_str("NSAppearanceNameDarkAqua"),
        ]);
        let found = match app.appearance() {
            None => script::AppearanceState::System,
            Some(appearance) => {
                let best = NSAppearance::bestMatchFromAppearancesWithNames(&appearance, &names);
                match best {
                    Some(name) if name.to_string() == "NSAppearanceNameDarkAqua" => {
                        script::AppearanceState::Dark
                    }
                    _ => script::AppearanceState::Light,
                }
            }
        };
        if found != state {
            self.fail(&format!(
                "expect-appearance: app is {found:?}, want {state:?}"
            ));
        }
    }

    /// Assert a titled window is visible or not.
    fn expect_window(&self, title: &str, state: script::WindowState) {
        // Exactly one window per title is allowed: the Settings window must be reused,
        // never duplicated.
        let app = NSApplication::sharedApplication(self.controller.mtm);
        let wanted = NSString::from_str(title);
        let windows = app.windows();
        let with_title: Vec<_> = windows
            .iter()
            .filter(|window| window.title() == wanted)
            .collect();
        let shown = with_title.iter().any(|window| window.isVisible());
        let want = matches!(state, script::WindowState::Shown);
        if shown != want {
            let now = if shown { "shown" } else { "hidden" };
            let titles: Vec<String> = windows
                .iter()
                .map(|window| {
                    format!(
                        "{:?}(visible: {})",
                        window.title().to_string(),
                        window.isVisible()
                    )
                })
                .collect();
            self.fail(&format!(
                "expect-window: {title:?} is {now}; app windows: {titles:?}"
            ));
        }
        if want && with_title.len() > 1 {
            self.fail(&format!(
                "expect-window: {} windows titled {title:?} exist",
                with_title.len()
            ));
        }
    }

    /// Assert which window is key.
    fn expect_key_window(&self, title: &str) {
        let app = NSApplication::sharedApplication(self.controller.mtm);
        let is_key = app
            .keyWindow()
            .is_some_and(|window| window_matches(&window, title));
        if !is_key {
            let current = app
                .keyWindow()
                .map(|window| window.title().to_string())
                .unwrap_or_else(|| "(none)".to_string());
            self.fail(&format!(
                "expect-key-window: key is {current:?}, want {title:?}"
            ));
        }
    }

    /// Assert which window is main (set by makeKeyAndOrderFront; works for apps that are
    /// not active, where nothing can be key).
    fn expect_main_window(&self, title: &str) {
        let app = NSApplication::sharedApplication(self.controller.mtm);
        let is_main = app
            .mainWindow()
            .is_some_and(|window| window_matches(&window, title));
        if !is_main {
            let current = app
                .mainWindow()
                .map(|window| window.title().to_string())
                .unwrap_or_else(|| "(none)".to_string());
            self.fail(&format!(
                "expect-main-window: main is {current:?}, want {title:?}"
            ));
        }
    }

    /// Assert a control's enabled state.
    fn expect_enabled(&self, identifier: &str, enabled: bool) {
        use objc2_app_kit::NSControl;
        let Some(view) = find_by_identifier(self.controller.mtm, identifier) else {
            self.fail(&format!("expect-enabled: no view {identifier:?}"));
            return;
        };
        let Some(control) = view.downcast_ref::<NSControl>() else {
            self.fail(&format!("expect-enabled: {identifier} is not a control"));
            return;
        };
        if control.isEnabled() != enabled {
            self.fail(&format!(
                "expect-enabled {identifier}: is {}, want {enabled}",
                control.isEnabled()
            ));
        }
    }

    /// Assert the current sidebar row height (compact vs two-line).
    fn expect_row_height(&self, points: f64) {
        // The height the table really gives its first row, not the layout setting it was
        // supposed to be computed from: a reload that forgot to tell the table must fail.
        let Some(height) = self.controller.window.sidebar.debug_row_height(0) else {
            self.fail("expect-row-height: the sidebar has no rows");
            return;
        };
        if (height - points).abs() > 0.01 {
            self.fail(&format!("expect-row-height: is {height}, want {points}"));
        }
    }

    /// Assert whether Claude Code's settings under this launch's HOME hold every Flaude hook.
    fn expect_hooks(&self, installed: bool) {
        let path = crate::agent_hooks::settings_path();
        let found = path
            .as_deref()
            .is_some_and(crate::agent_hooks::is_installed);
        if found != installed {
            self.fail(&format!(
                "expect-hooks: hooks installed is {found} ({path:?}), want {installed}"
            ));
        }
    }

    /// Assert whether Claude Code's `CLAUDE.md` under this launch's HOME holds the
    /// orchestrator instructions block (SPEC §3.19.11).
    fn expect_delegation(&self, installed: bool) {
        let settings = crate::agent_hooks::settings_path();
        let file = settings
            .as_deref()
            .and_then(|path| path.parent())
            .map(|dir| dir.join("CLAUDE.md"));
        let found = file
            .as_deref()
            .is_some_and(flaude_ctl::orchestration::is_installed);
        if found != installed {
            self.fail(&format!(
                "expect-delegation: instructions installed is {found} ({file:?}), want {installed}"
            ));
        }
    }

    /// Assert only the width of a view found by identifier (tolerance 0.5 pt).
    fn expect_width(&self, identifier: &str, points: f64) -> Result<(), String> {
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("expect-width: no view with identifier {identifier:?}"))?;
        let width = view.frame().size.width;
        if (width - points).abs() > 0.5 {
            return Err(format!(
                "expect-width {identifier}: is {width}, want {points}"
            ));
        }
        Ok(())
    }

    /// Assert a control's frame in its window (top-left origin, tolerance 0.5 pt).
    fn expect_frame(&self, identifier: &str, x: f64, y: f64, w: f64, h: f64) -> Result<(), String> {
        let view = find_by_identifier(self.controller.mtm, identifier)
            .ok_or_else(|| format!("expect-frame: no view with identifier {identifier:?}"))?;
        let window = view
            .window()
            .ok_or_else(|| format!("expect-frame: {identifier} has no window"))?;
        let frame = view.convertRect_toView(view.bounds(), None);
        let height = window.contentView().map_or_else(
            || window.frame().size.height,
            |content| content.frame().size.height,
        );
        let top = height - frame.origin.y - frame.size.height;
        let off = |want: f64, is: f64| (want - is).abs() > 0.5;
        if off(x, frame.origin.x)
            || off(y, top)
            || off(w, frame.size.width)
            || off(h, frame.size.height)
        {
            return Err(format!(
                "expect-frame {identifier}: is x={} y={} w={} h={}, want x={x} y={y} w={w} h={h}",
                frame.origin.x, top, frame.size.width, frame.size.height
            ));
        }
        Ok(())
    }

    fn fail(&self, message: &str) {
        self.failures.set(self.failures.get() + 1);
        eprintln!("flaude-debug-input: FAIL: {message}");
    }

    /// End of the script: clean quit on success, non-zero exit on any failure.
    fn quit(&self) {
        let failures = self.failures.get();
        self.write_result(failures);
        let app = NSApplication::sharedApplication(self.controller.mtm);
        if failures == 0 {
            // A driver quit is not a user quit: never wait on the busy-tab confirmation.
            // A background app has nobody to answer the modal, and quitting can land while
            // a fresh tab's shell is still starting.
            self.controller.skip_quit_confirm.set(true);
            // SAFETY: plain AppKit call; runs the normal quit path (state save, sockets).
            app.terminate(None);
            return;
        }
        eprintln!("flaude-debug-input: {failures} failed assertion(s)");
        // The same cleanup `applicationWillTerminate:` would do, then a non-zero status.
        Controller::shutdown();
        std::process::exit(1);
    }

    /// `signal TERM|HUP`: the result is written as for `quit` (the signal ends the process
    /// before anything else could), then the signal is delivered to this process. The
    /// signal source saves the session and exits (SPEC §8.1.1); without it the default
    /// action would terminate the app with the save still pending.
    fn signal(&self, signal: script::TerminationSignal) {
        let failures = self.failures.get();
        self.write_result(failures);
        if failures != 0 {
            eprintln!("flaude-debug-input: {failures} failed assertion(s)");
            Controller::shutdown();
            std::process::exit(1);
        }
        // SAFETY: `kill` to our own pid delivers the signal to the process (as a real
        // `kill` does; `raise` would aim it at this thread, which the signal source does
        // not see); the number is one of the two termination signals the app handles.
        unsafe {
            libc::kill(libc::getpid(), signal.number());
        }
    }

    fn write_result(&self, failures: usize) {
        let Some(path) = std::env::var_os(RESULT_PATH_ENV) else {
            return;
        };
        let text = if failures == 0 {
            "ok\n".to_string()
        } else {
            format!("failures: {failures}\n")
        };
        if let Err(error) = std::fs::write(path, text) {
            eprintln!("flaude-debug-input: cannot write result: {error}");
        }
    }
}

/// The app's visible window with this exact title.
fn window_titled(
    mtm: objc2::MainThreadMarker,
    title: &str,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    let app = NSApplication::sharedApplication(mtm);
    let wanted = NSString::from_str(title);
    app.windows()
        .into_iter()
        .find(|window| window.title() == wanted)
}

/// The window carrying this accessibility identifier (the main window's title follows
/// the active tab, so `activate` addresses it as `main.window`).
fn window_with_identifier(
    mtm: objc2::MainThreadMarker,
    identifier: &str,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use objc2_app_kit::NSUserInterfaceItemIdentification as _;
    let app = NSApplication::sharedApplication(mtm);
    let wanted = NSString::from_str(identifier);
    app.windows()
        .into_iter()
        .find(|window| window.identifier().map(|id| id == wanted).unwrap_or(false))
}

/// Whether `window` is the one named `wanted`: by its title, or by its identifier (the main
/// window's title follows the active tab, so scripts name it by `main.window`).
fn window_matches(window: &objc2_app_kit::NSWindow, wanted: &str) -> bool {
    use objc2_app_kit::NSUserInterfaceItemIdentification as _;
    window.title().to_string() == wanted
        || window
            .identifier()
            .is_some_and(|identifier| identifier.to_string() == wanted)
}

/// The message for a parsed command that reached a handler with no arm for it. A command
/// that falls through a router group must FAIL the script: a silent `Ok(())` here once made
/// a dozen `expect-*` assertions pass without checking anything.
fn unhandled(command: &Command, handler: &str) -> String {
    format!("driver bug: {command:?} reached {handler}, which has no arm for it")
}

/// Depth-first search for a view with this accessibility identifier, across all windows.
fn find_by_identifier(
    mtm: objc2::MainThreadMarker,
    identifier: &str,
) -> Option<objc2::rc::Retained<NSView>> {
    let app = NSApplication::sharedApplication(mtm);
    let wanted = NSString::from_str(identifier);
    for window in app.windows() {
        let Some(content) = window.contentView() else {
            continue;
        };
        if let Some(hit) = search_subviews(&content, &wanted) {
            return Some(hit);
        }
    }
    None
}

fn search_subviews(view: &NSView, wanted: &NSString) -> Option<objc2::rc::Retained<NSView>> {
    use objc2_app_kit::NSUserInterfaceItemIdentification;
    if view
        .identifier()
        .is_some_and(|id| id.to_string() == wanted.to_string())
    {
        return Some(view.retain());
    }
    for subview in view.subviews() {
        if let Some(hit) = search_subviews(&subview, wanted) {
            return Some(hit);
        }
    }
    None
}

/// Send a control's own action to its own target, the same path a user flip takes.
fn fire_action(control: &objc2_app_kit::NSControl) {
    use objc2::MainThreadOnly;
    let app = NSApplication::sharedApplication(control.mtm());
    let Some(action) = control.action() else {
        return;
    };
    let target = control.target();
    // SAFETY: the selector and target come from the control itself, exactly what AppKit
    // uses when a real click fires it.
    unsafe { app.sendAction_to_from(action, target.as_deref(), Some(control)) };
}

/// One numeric value of a snapshot by field name: `app.cpu` (percent of one core),
/// `app.mem` (MB), `app.threads`, `tab<N>.cpu`, `tab<N>.mem`, `total.cpu`, `total.mem`.
/// `None` when the field is unknown or unreadable.
fn activity_value(snapshot: &crate::activity::Snapshot, field: &str) -> Option<f64> {
    const MB: f64 = 1024.0 * 1024.0;
    let (row, part) = field.split_once('.')?;
    let usage = match row {
        "app" => &snapshot.app,
        "total" => &snapshot.total,
        tab => {
            let index: usize = tab.strip_prefix("tab")?.parse().ok()?;
            &snapshot.tabs.get(index)?.usage
        }
    };
    match part {
        "cpu" => usage.cpu_percent,
        "mem" => usage.memory_bytes.map(|bytes| bytes as f64 / MB),
        "threads" => usage.threads.map(f64::from),
        _ => None,
    }
}

/// Dotted lookup in a parsed TOML document, compared as strings.
fn lookup(value: &toml::Value, key: &str) -> Option<String> {
    let mut current = value;
    for part in key.split('.') {
        current = current.get(part)?;
    }
    Some(match current {
        toml::Value::String(text) => text.clone(),
        other => other.to_string(),
    })
}
