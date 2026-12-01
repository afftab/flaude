//! Pure parser for the input-driver script format (SPEC §11.4.2).
//!
//! One command per line, `#` starts a comment (outside quotes), blank lines are skipped.
//! Arguments are whitespace-separated; an argument containing spaces goes in double quotes
//! (`\"` escapes a quote). Nothing here touches AppKit, so the grammar is fully unit-tested.

use flaude_proto::{AgentKind, kind_from_name};

/// A named key with a real macOS virtual key code (the table lives in `events.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Named(String),
    Char(char),
}

/// A key chord: modifiers plus one key, as written in `key cmd+shift+r`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
    pub key: Key,
}

/// Where keyboard focus is expected to be (`expect-focus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Terminal,
    Field,
}

/// What the sidebar is expected to show (`expect-sidebar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarState {
    Shown,
    Hidden,
}

/// A window visibility expectation (`expect-window`); also the pinned-group divider
/// (`expect-divider`) and the header hue dot (`expect-header-dot`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    Shown,
    Hidden,
}

/// The app-level appearance expectation (`expect-appearance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceState {
    System,
    Light,
    Dark,
}

/// Switch state for `set-switch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchState {
    On,
    Off,
}

/// A termination signal the app saves the session on (`signal`, SPEC §8.1.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminationSignal {
    Term,
    Hup,
}

impl TerminationSignal {
    pub fn number(self) -> i32 {
        match self {
            TerminationSignal::Term => libc::SIGTERM,
            TerminationSignal::Hup => libc::SIGHUP,
        }
    }
}

/// One script command (SPEC §11.4.2; `ExpectCloseButton` is a Flaude extension, see `mod.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Wait(u64),
    Click {
        x: f64,
        y: f64,
        count: usize,
    },
    RightClick {
        x: f64,
        y: f64,
    },
    Move {
        x: f64,
        y: f64,
    },
    Drag {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    Key(Chord),
    Type(String),
    ClickRow {
        row: usize,
        count: usize,
    },
    ClickTitle {
        tab: usize,
        count: usize,
    },
    MenuItem {
        menu: String,
        item: String,
    },
    ExpectTitle {
        tab: usize,
        text: String,
    },
    /// Give a tab a custom title (needed to tell tabs apart without a key window).
    RenameTab {
        tab: usize,
        text: String,
    },
    /// Whether tab `tab` is pinned (SPEC §3.17.2).
    ExpectPinned {
        tab: usize,
        pinned: bool,
    },
    /// The palette slot tab `tab` draws (SPEC §3.16.2).
    ExpectTabColor {
        tab: usize,
        slot: u8,
    },
    /// The flattened visual order, pinned first (SPEC §3.17.2), by resolved title.
    ExpectTabOrder {
        titles: Vec<String>,
    },
    /// The header row above the terminal pane shows `text` (SPEC §3.2.5); the empty
    /// string asserts the title is hidden.
    ExpectHeaderTitle {
        text: String,
    },
    /// The config-notice pill shows `text` (SPEC §4.3.2b); the empty string asserts it
    /// is hidden.
    ExpectNotice {
        text: String,
    },
    /// Tab `tab`'s stored working directory is exactly `path` (SPEC §3.4.2: the directory
    /// follows the shell's `cd`).
    /// `expect-hooks installed|missing`: whether Claude Code's settings (under the launch's
    /// HOME) hold every Flaude hook (SPEC §3.8.5).
    ExpectHooks {
        installed: bool,
    },
    /// `expect-delegation installed|missing`: whether Claude Code's `CLAUDE.md` (under the
    /// launch's HOME) holds the orchestrator instructions block (SPEC §3.19.11).
    ExpectDelegation {
        installed: bool,
    },
    ExpectCwd {
        tab: usize,
        path: String,
    },
    ExpectFocus(Focus),
    /// Put tab `tab` into an agent kind without starting a real agent (`set-agent-kind`).
    SetAgentKind {
        tab: usize,
        kind: AgentKind,
    },
    /// `job-fake <id> running|done|failed|lost`: write a fixture job folder under
    /// `$FLAUDE_JOBS_DIR` and, when no tab runs the job yet, open its worker tab through
    /// the real `tab.new` request path (SPEC §3.19). `running` holds the job's flock from
    /// this process until a later `job-fake` ends it (the killed wrapper of `lost`).
    JobFake {
        id: u64,
        state: JobFakeState,
    },
    /// The state tab `tab`'s job currently has (`expect-job-state`), as the app computed
    /// it from the folder (SPEC §3.19.6).
    ExpectJobState {
        tab: usize,
        state: JobFakeState,
    },
    /// The job folder `<id>` exists or not (`expect-job-folder <id> present|gone`): the
    /// boot prune of SPEC §3.19.7.
    ExpectJobFolder {
        id: u64,
        present: bool,
    },
    /// The kind tab `tab` currently shows (`expect-agent-kind`).
    ExpectAgentKind {
        tab: usize,
        kind: AgentKind,
    },
    ExpectCloseButton {
        row: usize,
    },
    ExpectTabs(usize),
    ExpectSidebar(SidebarState),
    /// Flaude extensions for the Settings window (SPEC §3.14 tests).
    TargetWindow {
        title: String,
    },
    ClickId {
        identifier: String,
    },
    SetSwitch {
        identifier: String,
        state: SwitchState,
    },
    /// A switch's current state (`expect-switch <identifier> <on|off>`): the control
    /// itself, not the config value.
    ExpectSwitch {
        identifier: String,
        state: SwitchState,
    },
    SetSegment {
        identifier: String,
        index: usize,
    },
    SelectPopup {
        identifier: String,
        title: String,
    },
    SetStepper {
        identifier: String,
        value: f64,
    },
    ExpectConfig {
        key: String,
        value: String,
    },
    ExpectConfigText {
        contained: String,
    },
    ExpectOverrideTheme {
        line: String,
    },
    ExpectThemeBg {
        hex: String,
    },
    ExpectAppearance(AppearanceState),
    /// The colour scheme tab `tab`'s surface was given (`expect-surface-scheme`, the
    /// forced-mode record of SPEC §3.14.3).
    ExpectSurfaceScheme {
        tab: usize,
        dark: bool,
    },
    ExpectWindow {
        title: String,
        state: WindowState,
    },
    ExpectKeyWindow {
        title: String,
    },
    ExpectMainWindow {
        title: String,
    },
    ExpectEnabled {
        identifier: String,
        enabled: bool,
    },
    ExpectRowHeight {
        points: f64,
    },
    ExpectFrame {
        identifier: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    /// `expect-width <identifier> <points>`: only the width of a view (tolerance 0.5 pt).
    ExpectWidth {
        identifier: String,
        points: f64,
    },
    /// Flaude extensions for the Activity panel (SPEC §3.15 tests): the sampler-invocation
    /// count, and one numeric value of the last snapshot (`app.cpu`, `tab2.mem`, ...).
    /// `mark-samples`: remember the sampler count now (see `expect-samples-since`).
    MarkSamples,
    /// `expect-samples-since <min> <max>`: samples taken since the last `mark-samples`.
    ExpectSamplesSince {
        min: u64,
        max: u64,
    },
    ExpectSamples {
        min: u64,
        max: u64,
    },
    ExpectActivity {
        field: String,
        min: f64,
        max: f64,
    },
    /// Scroll the view under the pointer by `delta` pixels (precise deltas; positive =
    /// down). Proves that scrolled-out sections of the Settings column (SPEC §3.14.2)
    /// really become reachable.
    Scroll {
        delta: f64,
    },
    /// The control with this identifier is inside its window's visible content.
    ExpectVisible {
        identifier: String,
    },
    /// A real click into the titled window's title bar, which makes macOS activate the
    /// app (cooperative activation denies background `activateIgnoringOtherApps`).
    /// Without a title, the app's main window (`main.window`) is used.
    Activate {
        title: Option<String>,
    },
    /// Post one agent hook event for the active tab through the same path the control
    /// socket uses (`agent.event`, SPEC §7.5.3): a stand-in for a real agent's hooks, so
    /// the status and notification rules can be driven (SPEC §7.3.2, §7.7.2).
    AgentEvent {
        event: String,
    },
    /// `subagent-start <id> <type> [transcript]`: a `SubagentStart` hook for the active tab with
    /// the session transcript path the hook would carry (a leading `$HOME` expands), SPEC §3.18.
    SubagentStart {
        id: String,
        kind: String,
        transcript: Option<String>,
    },
    /// `open-subagent <tab> <index>`: what a click on a sub-agent row does (SPEC §3.18).
    OpenSubagent {
        tab: usize,
        index: usize,
    },
    /// `expect-viewer shown|hidden`: whether the sub-agent panel is open.
    ExpectViewer {
        shown: bool,
    },
    /// `expect-viewer-text <substring>`: the panel's text contains this.
    ExpectViewerText {
        text: String,
    },
    /// How many desktop notifications have been posted this launch (`expect-notify`). The
    /// count comes from the debug record, never from a real system notification.
    ExpectNotifications(usize),
    /// How many posted notifications are still delivered, i.e. not cleared yet
    /// (`expect-notify-delivered`): the notifier's mirror of Notification Center.
    ExpectDelivered(usize),
    /// Handle the real `Action::OpenUrl` (what a cmd-click on a link delivers,
    /// SPEC §4.4). The command fails when the open starts inside the call: the whole
    /// open waits for the libghostty callback stack to unwind.
    OpenUrl {
        url: String,
    },
    /// How many times the open of a link has started (`expect-open-url`): the debug
    /// counter behind the suppressed launch, so nothing is really asked or opened.
    ExpectOpenUrl(usize),
    /// The external-effect seam recorded a suppressed request (`expect-opened
    /// <open|reveal> <substring>`): a request of `kind` whose target contains
    /// `substring` was asked for and recorded instead of run, so the scripted click
    /// never opened, revealed or beeped on the user's desktop (SPEC §11.4).
    ExpectOpened {
        kind: &'static str,
        needle: String,
    },
    /// A program in tab `tab` asked for (or withdrew) secure keyboard input, through the
    /// same path the SECURE_INPUT action takes (`secure-input <tab> on|off`, SPEC §4.5).
    SecureInput {
        tab: usize,
        on: bool,
    },
    /// Whether tab `tab`'s secure-input request is remembered (`expect-secure-wanted`).
    ExpectSecureWanted {
        tab: usize,
        wanted: bool,
    },
    /// Whether secure input is currently applied (`expect-secure-input`): under the driver
    /// the app is never frontmost, so this stays off the whole run.
    ExpectSecureInput(bool),
    /// The find pill is shown or hidden (`expect-find shown|hidden`).
    ExpectFind(WindowState),
    /// The find field holds exactly this text (`expect-find-text <text>`; the empty string
    /// asserts an empty field, i.e. no search was restored or started in secret).
    ExpectFindText(String),
    /// How many debounced `search:` bindings have run (`expect-find-searches`): after Find
    /// closed, none may run (a hidden search would be invisible to the user).
    ExpectFindSearches(usize),
    /// A main-menu item validates to enabled or disabled
    /// (`expect-menu-enabled "<Menu>" "<Item>" <true|false>`): the item's real
    /// `isEnabled` after a validation pass (SPEC §6.5).
    ExpectMenuEnabled {
        menu: String,
        item: String,
        enabled: bool,
    },
    /// The Dock badge shows this number of tabs needing input (`expect-badge`, SPEC §7.7.4).
    ExpectBadge(usize),
    /// The pinned-group divider below the pinned tabs is drawn or not (`expect-divider`,
    /// SPEC §3.17.2).
    ExpectDivider(WindowState),
    /// Resize the main window (`resize-window <width> <height>`), as a user's drag would.
    ResizeWindow {
        width: f64,
        height: f64,
    },
    /// The header's hue dot sits just left of the centred title text
    /// (`expect-header-dot-before-title`): it was re-placed after the last resize.
    ExpectHeaderDotPlaced,
    /// The exit banner shows this text, or no banner at all (`expect-banner`, empty = hidden).
    ExpectBanner(String),
    /// Whether `row`'s title field is in its rename state (`expect-row-editable <row> <true|false>`).
    ExpectRowEditable {
        row: usize,
        editing: bool,
    },
    /// The header's hue dot: shown (with the active tab's hue in the current theme) or
    /// hidden (`expect-header-dot`, SPEC §3.16.3c).
    ExpectHeaderDot(WindowState),
    /// Show the hover state of `row` without a mouse (`hover-row`, through the sidebar's own
    /// hover path, so no key window is needed): `expect-close` then sees the row's button.
    HoverRow(usize),
    /// Deliver a termination signal to this very process (`signal TERM|HUP`, SPEC §8.1.1):
    /// the signal source saves the session and exits, so it ends the script like `quit`.
    Signal(TerminationSignal),
    Quit,
}

/// The states a worker job can have (SPEC §3.19.4c): the four a `job-fake` fixture can
/// write, plus `pending` which only the app computes. `done` and `failed` carry the
/// fixture exit codes 0 and 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobFakeState {
    Pending,
    Running,
    Done,
    Failed,
    Lost,
}

impl JobFakeState {
    /// The word the script writes.
    pub fn name(self) -> &'static str {
        match self {
            JobFakeState::Pending => "pending",
            JobFakeState::Running => "running",
            JobFakeState::Done => "done",
            JobFakeState::Failed => "failed",
            JobFakeState::Lost => "lost",
        }
    }

    /// The word in a script (`pending|running|done|failed|lost`).
    fn from_word(word: &str) -> Option<JobFakeState> {
        match word {
            "pending" => Some(JobFakeState::Pending),
            "running" => Some(JobFakeState::Running),
            "done" => Some(JobFakeState::Done),
            "failed" => Some(JobFakeState::Failed),
            "lost" => Some(JobFakeState::Lost),
            _ => None,
        }
    }
}

/// A parse failure with its 1-based line number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

fn err(line: usize, message: impl Into<String>) -> ParseError {
    ParseError {
        line,
        message: message.into(),
    }
}

/// Split `text` into lines of tokens: whitespace outside quotes separates tokens, `"`
/// quotes (with `\"` and `\\` escapes), and an unquoted `#` starts a comment.
/// Tokenize one raw line: whitespace outside quotes separates tokens, `"` quotes (with
/// `\"` and `\\` escapes), and an unquoted `#` starts a comment. Blank and comment-only
/// lines come back empty.
fn tokenize_line(line: usize, raw: &str) -> Result<Vec<String>, ParseError> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    let mut in_token = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') => quoted = false,
            (true, '\\') => read_escape(&mut chars, line, &mut token)?,
            (true, other) => token.push(other),
            (false, '"') => {
                quoted = true;
                in_token = true;
            }
            (false, '#') => break,
            (false, c) if c.is_whitespace() => end_token(&mut tokens, &mut token, &mut in_token),
            (false, other) => {
                token.push(other);
                in_token = true;
            }
        }
    }
    if quoted {
        return Err(err(line, "unterminated quote"));
    }
    if in_token {
        tokens.push(token);
    }
    Ok(tokens)
}

/// Consume the character after a `\\` inside quotes: only `\"` and `\\` are escapes.
fn read_escape(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    line: usize,
    token: &mut String,
) -> Result<(), ParseError> {
    match chars.next() {
        Some(escape @ ('"' | '\\')) => {
            token.push(escape);
            Ok(())
        }
        Some(other) => Err(err(line, format!("bad escape \\{other}"))),
        None => Err(err(line, "unterminated escape")),
    }
}

/// Whitespace ends the current token, if one is open.
fn end_token(tokens: &mut Vec<String>, token: &mut String, in_token: &mut bool) {
    if *in_token {
        tokens.push(std::mem::take(token));
        *in_token = false;
    }
}

/// Split `text` into numbered lines of tokens; lines with no tokens are dropped.
fn tokenize(text: &str) -> Result<Vec<(usize, Vec<String>)>, ParseError> {
    let mut lines = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let tokens = tokenize_line(index + 1, raw)?;
        if !tokens.is_empty() {
            lines.push((index + 1, tokens));
        }
    }
    Ok(lines)
}

fn number(token: &str, line: usize, what: &str) -> Result<f64, ParseError> {
    token
        .parse::<f64>()
        .map_err(|_| err(line, format!("bad {what}: {token}")))
}

fn whole(token: &str, line: usize, what: &str) -> Result<u64, ParseError> {
    token
        .parse::<u64>()
        .map_err(|_| err(line, format!("bad {what}: {token}")))
}

fn index(token: &str, line: usize, what: &str) -> Result<usize, ParseError> {
    token
        .parse::<usize>()
        .map_err(|_| err(line, format!("bad {what}: {token}")))
}

fn text_arg(args: &[String], line: usize, what: &str) -> Result<String, ParseError> {
    let Some(value) = args.first() else {
        return Err(err(line, format!("missing {what}")));
    };
    Ok(value.clone())
}

fn point(args: &[String], line: usize) -> Result<(f64, f64), ParseError> {
    let x = number(&args[0], line, "x")?;
    let y = number(&args[1], line, "y")?;
    Ok((x, y))
}

/// Parse one `key` chord such as `cmd+shift+r`, `return`, `ctrl+tab`.
fn chord(spec: &str, line: usize) -> Result<Chord, ParseError> {
    let parts: Vec<&str> = spec.split('+').collect();
    let (mods, key) = parts.split_at(parts.len() - 1);
    let mut out = Chord {
        command: false,
        shift: false,
        option: false,
        control: false,
        key: Key::Named(String::new()),
    };
    for part in mods {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" => out.command = true,
            "shift" => out.shift = true,
            "opt" | "option" | "alt" => out.option = true,
            "ctrl" | "control" => out.control = true,
            "" => return Err(err(line, "empty modifier in chord")),
            other => return Err(err(line, format!("unknown modifier: {other}"))),
        }
    }
    let key = key[0];
    let mut characters = key.chars();
    out.key = match (characters.next(), characters.next()) {
        (Some(c), None) => Key::Char(c),
        _ => Key::Named(key.to_ascii_lowercase()),
    };
    if matches!(&out.key, Key::Named(name) if name.is_empty()) {
        return Err(err(line, "missing key"));
    }
    Ok(out)
}

/// Reject `args` unless it holds exactly `n` arguments; `usage` names the command.
fn exactly(args: &[String], line: usize, n: usize, usage: &str) -> Result<(), ParseError> {
    if args.len() != n {
        return Err(err(line, format!("{usage} needs {n} argument(s)")));
    }
    Ok(())
}

/// Reject `args` unless it holds exactly one argument; `usage` names the command.
fn single(args: &[String], line: usize, usage: &str) -> Result<(), ParseError> {
    if args.is_empty() {
        return Err(err(line, format!("{usage} needs one argument")));
    }
    if args.len() > 1 {
        return Err(err(line, format!("{usage} takes one argument")));
    }
    Ok(())
}

/// The optional click count (1 when absent), which must be at least 1.
fn click_count(token: Option<&String>, line: usize) -> Result<usize, ParseError> {
    let count = match token {
        Some(token) => index(token, line, "count")?,
        None => 1,
    };
    if count == 0 {
        return Err(err(line, "count must be at least 1"));
    }
    Ok(count)
}

/// `wait <ms>`
fn wait_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "wait <ms>")?;
    Ok(Command::Wait(whole(&args[0], line, "ms")?))
}

/// `click <x> <y> [count]`
fn click_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    if args.len() < 2 || args.len() > 3 {
        return Err(err(line, "click needs <x> <y> [count]"));
    }
    let (x, y) = point(args, line)?;
    let count = click_count(args.get(2), line)?;
    Ok(Command::Click { x, y, count })
}

/// `rightclick <x> <y>`
fn rightclick_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "rightclick <x> <y>")?;
    let (x, y) = point(args, line)?;
    Ok(Command::RightClick { x, y })
}

/// `move <x> <y>`
fn move_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "move <x> <y>")?;
    let (x, y) = point(args, line)?;
    Ok(Command::Move { x, y })
}

/// `drag <x1> <y1> <x2> <y2>`
fn drag_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 4, "drag <x1> <y1> <x2> <y2>")?;
    let x1 = number(&args[0], line, "x1")?;
    let y1 = number(&args[1], line, "y1")?;
    let x2 = number(&args[2], line, "x2")?;
    let y2 = number(&args[3], line, "y2")?;
    Ok(Command::Drag { x1, y1, x2, y2 })
}

/// `key <chord>`
fn key_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "key <chord>")?;
    Ok(Command::Key(chord(&args[0], line)?))
}

/// `type <text>`
fn type_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    Ok(Command::Type(text_arg(args, line, "text")?))
}

/// `click-row <row> [count]`
fn click_row_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    if args.is_empty() || args.len() > 2 {
        return Err(err(line, "click-row needs <row> [count]"));
    }
    let row = index(&args[0], line, "row index")?;
    let count = click_count(args.get(1), line)?;
    Ok(Command::ClickRow { row, count })
}

/// `click-title <tab> [count]`
fn click_title_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    if args.is_empty() || args.len() > 2 {
        return Err(err(line, "click-title needs <tab index> [count]"));
    }
    let tab = index(&args[0], line, "tab index")?;
    let count = click_count(args.get(1), line)?;
    Ok(Command::ClickTitle { tab, count })
}

/// `menu-item "<Menu>" "<Item>"`
fn menu_item_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, r#"menu-item "<Menu>" "<Item>""#)?;
    Ok(Command::MenuItem {
        menu: args[0].clone(),
        item: args[1].clone(),
    })
}

/// `expect-title <tab> <text>`
fn expect_title_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-title <tab index> <text>")?;
    Ok(Command::ExpectTitle {
        tab: index(&args[0], line, "tab index")?,
        text: args[1].clone(),
    })
}

/// `expect-header-title <text>` (empty text asserts the header title is hidden)
fn expect_header_title_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    let (min, max) = (1, 1);
    if args.len() < min || args.len() > max {
        return Err(err(line, "expect-header-title <text>"));
    }
    Ok(Command::ExpectHeaderTitle {
        text: args[0].clone(),
    })
}

/// `rename-tab <tab> <text>`
fn rename_tab_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "rename-tab <tab index> <text>")?;
    Ok(Command::RenameTab {
        tab: index(&args[0], line, "tab index")?,
        text: args[1].clone(),
    })
}

/// `expect-pinned <tab> <true|false>`
fn expect_pinned_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-pinned <tab index> <true|false>")?;
    let pinned = match args[1].as_str() {
        "true" => true,
        "false" => false,
        other => return Err(err(line, format!("unknown boolean: {other}"))),
    };
    Ok(Command::ExpectPinned {
        tab: index(&args[0], line, "tab index")?,
        pinned,
    })
}

/// `expect-tab-color <tab> <slot>`
fn expect_tab_color_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-tab-color <tab index> <slot>")?;
    let slot = whole(&args[1], line, "slot")?;
    if slot >= u64::from(crate::tabs::HUE_COUNT) {
        return Err(err(line, format!("slot {slot} is outside the palette")));
    }
    Ok(Command::ExpectTabColor {
        tab: index(&args[0], line, "tab index")?,
        slot: slot as u8,
    })
}

/// `expect-tab-order <title>…`: the tabs in their visual order.
fn expect_tab_order_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    if args.is_empty() {
        return Err(err(line, "expect-tab-order needs at least one title"));
    }
    Ok(Command::ExpectTabOrder {
        titles: args.to_vec(),
    })
}

/// `expect-focus terminal|field`
fn expect_focus_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-focus terminal|field")?;
    let focus = match args[0].as_str() {
        "terminal" => Focus::Terminal,
        "field" => Focus::Field,
        other => return Err(err(line, format!("unknown focus target: {other}"))),
    };
    Ok(Command::ExpectFocus(focus))
}

/// `expect-close <row>`
fn expect_close_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 1, "expect-close <row>")?;
    Ok(Command::ExpectCloseButton {
        row: index(&args[0], line, "row index")?,
    })
}

/// `expect-tabs <count>`
fn expect_tabs_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 1, "expect-tabs <count>")?;
    Ok(Command::ExpectTabs(index(&args[0], line, "tab count")?))
}

/// `set-agent-kind <tab> <kind>`
fn set_agent_kind_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "set-agent-kind <tab> <kind>")?;
    Ok(Command::SetAgentKind {
        tab: index(&args[0], line, "tab index")?,
        kind: agent_kind(&args[1], line)?,
    })
}

/// `expect-agent-kind <tab> <kind>`
fn expect_agent_kind_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-agent-kind <tab> <kind>")?;
    Ok(Command::ExpectAgentKind {
        tab: index(&args[0], line, "tab index")?,
        kind: agent_kind(&args[1], line)?,
    })
}

/// An agent kind name exactly as `AgentKind::name` writes it.
fn agent_kind(token: &str, line: usize) -> Result<AgentKind, ParseError> {
    kind_from_name(token).ok_or_else(|| err(line, format!("unknown agent kind: {token}")))
}

/// `job-fake <id> running|done|failed|lost`
fn job_fake_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "job-fake <id> running|done|failed|lost")?;
    let state = job_fake_state(&args[1], line)?;
    if state == JobFakeState::Pending {
        return Err(err(
            line,
            "job-fake writes what the wrapper would: pending is only ever computed",
        ));
    }
    Ok(Command::JobFake {
        id: whole(&args[0], line, "job id")?,
        state,
    })
}

/// `expect-job-state <tab> pending|running|done|failed|lost`
fn expect_job_state_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-job-state <tab> <state>")?;
    Ok(Command::ExpectJobState {
        tab: index(&args[0], line, "tab index")?,
        state: job_fake_state(&args[1], line)?,
    })
}

/// `expect-job-folder <id> present|gone`
fn expect_job_folder_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-job-folder <id> present|gone")?;
    let present = match args[1].as_str() {
        "present" => true,
        "gone" => false,
        other => return Err(err(line, format!("unknown folder state: {other}"))),
    };
    Ok(Command::ExpectJobFolder {
        id: whole(&args[0], line, "job id")?,
        present,
    })
}

/// One job-state word.
fn job_fake_state(token: &str, line: usize) -> Result<JobFakeState, ParseError> {
    JobFakeState::from_word(token).ok_or_else(|| err(line, format!("unknown job state: {token}")))
}

/// `expect-sidebar shown|hidden`
fn expect_sidebar_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-sidebar shown|hidden")?;
    let state = match args[0].as_str() {
        "shown" => SidebarState::Shown,
        "hidden" => SidebarState::Hidden,
        other => return Err(err(line, format!("unknown sidebar state: {other}"))),
    };
    Ok(Command::ExpectSidebar(state))
}

/// `target-window <title>`
fn target_window_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "target-window <title>")?;
    Ok(Command::TargetWindow {
        title: args[0].clone(),
    })
}

/// `click-id <identifier>`
fn click_id_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "click-id <identifier>")?;
    Ok(Command::ClickId {
        identifier: args[0].clone(),
    })
}

/// `set-switch <identifier> <on|off>`
fn set_switch_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "set-switch <identifier> <on|off>")?;
    let state = match args[1].as_str() {
        "on" => SwitchState::On,
        "off" => SwitchState::Off,
        other => return Err(err(line, format!("unknown switch state: {other}"))),
    };
    Ok(Command::SetSwitch {
        identifier: args[0].clone(),
        state,
    })
}

/// `expect-switch <identifier> <on|off>`
fn expect_switch_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-switch <identifier> <on|off>")?;
    let state = match args[1].as_str() {
        "on" => SwitchState::On,
        "off" => SwitchState::Off,
        other => return Err(err(line, format!("unknown switch state: {other}"))),
    };
    Ok(Command::ExpectSwitch {
        identifier: args[0].clone(),
        state,
    })
}

/// `set-segment <identifier> <index>`
fn set_segment_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "set-segment <identifier> <index>")?;
    Ok(Command::SetSegment {
        identifier: args[0].clone(),
        index: index(&args[1], line, "segment index")?,
    })
}

/// `select-popup <identifier> "<title>"`
fn select_popup_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "select-popup <identifier> <title>")?;
    Ok(Command::SelectPopup {
        identifier: args[0].clone(),
        title: args[1].clone(),
    })
}

/// `set-stepper <identifier> <value>`
fn set_stepper_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "set-stepper <identifier> <value>")?;
    Ok(Command::SetStepper {
        identifier: args[0].clone(),
        value: number(&args[1], line, "stepper value")?,
    })
}

/// `expect-config <dotted.key> <value>`
fn expect_config_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-config <key> <value>")?;
    Ok(Command::ExpectConfig {
        key: args[0].clone(),
        value: args[1].clone(),
    })
}

/// `expect-config-text "<contained>"`
fn expect_config_text_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-config-text <text>")?;
    Ok(Command::ExpectConfigText {
        contained: args[0].clone(),
    })
}

/// `expect-override-theme <line|none>`
fn expect_override_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-override-theme <line|none>")?;
    Ok(Command::ExpectOverrideTheme {
        line: args[0].clone(),
    })
}

/// `expect-theme-bg <#rrggbb>`
fn expect_theme_bg_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-theme-bg <#rrggbb>")?;
    Ok(Command::ExpectThemeBg {
        hex: args[0].clone(),
    })
}

/// `expect-appearance <system|light|dark>`
fn expect_appearance_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-appearance <system|light|dark>")?;
    let state = match args[0].as_str() {
        "system" => AppearanceState::System,
        "light" => AppearanceState::Light,
        "dark" => AppearanceState::Dark,
        other => return Err(err(line, format!("unknown appearance: {other}"))),
    };
    Ok(Command::ExpectAppearance(state))
}

/// `expect-notice <text>` (empty text asserts the notice pill is hidden)
fn expect_notice_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    let (min, max) = (1, 1);
    if args.len() < min || args.len() > max {
        return Err(err(line, "expect-notice <text>"));
    }
    Ok(Command::ExpectNotice {
        text: args[0].clone(),
    })
}

/// `expect-surface-scheme <tab> <light|dark>`
fn expect_surface_scheme_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-surface-scheme <tab> <light|dark>")?;
    let dark = match args[1].as_str() {
        "light" => false,
        "dark" => true,
        other => return Err(err(line, format!("unknown scheme: {other}"))),
    };
    Ok(Command::ExpectSurfaceScheme {
        tab: index(&args[0], line, "tab index")?,
        dark,
    })
}

fn window_state(token: &str, line: usize) -> Result<WindowState, ParseError> {
    match token {
        "shown" => Ok(WindowState::Shown),
        "hidden" => Ok(WindowState::Hidden),
        other => Err(err(
            line,
            format!("unknown state: {other} (shown or hidden)"),
        )),
    }
}

/// `expect-window <title> <shown|hidden>`
fn expect_window_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-window <title> <shown|hidden>")?;
    let state = window_state(&args[1], line)?;
    Ok(Command::ExpectWindow {
        title: args[0].clone(),
        state,
    })
}

/// `expect-key-window <title>`
fn expect_key_window_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-key-window <title>")?;
    Ok(Command::ExpectKeyWindow {
        title: args[0].clone(),
    })
}

/// `expect-main-window <title>`
fn expect_main_window_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-main-window <title>")?;
    Ok(Command::ExpectMainWindow {
        title: args[0].clone(),
    })
}

/// `expect-enabled <identifier> <true|false>`
fn expect_enabled_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-enabled <identifier> <true|false>")?;
    let enabled = match args[1].as_str() {
        "true" => true,
        "false" => false,
        other => return Err(err(line, format!("unknown boolean: {other}"))),
    };
    Ok(Command::ExpectEnabled {
        identifier: args[0].clone(),
        enabled,
    })
}

/// `expect-row-height <points>`
fn expect_row_height_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-row-height <points>")?;
    Ok(Command::ExpectRowHeight {
        points: number(&args[0], line, "row height")?,
    })
}

/// `expect-frame <identifier> <x> <y> <w> <h>` (window points, top-left origin)
fn expect_frame_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 5, "expect-frame <identifier> <x> <y> <w> <h>")?;
    Ok(Command::ExpectFrame {
        identifier: args[0].clone(),
        x: number(&args[1], line, "x")?,
        y: number(&args[2], line, "y")?,
        w: number(&args[3], line, "w")?,
        h: number(&args[4], line, "h")?,
    })
}

/// `mark-samples`
fn mark_samples_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 0, "mark-samples")?;
    Ok(Command::MarkSamples)
}

/// `expect-samples-since <min> <max>`
fn expect_samples_since_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-samples-since <min> <max>")?;
    let min = number(&args[0], line, "min")?;
    let max = number(&args[1], line, "max")?;
    Ok(Command::ExpectSamplesSince {
        min: min as u64,
        max: max as u64,
    })
}

/// `expect-width <identifier> <points>`
fn expect_width_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-width <identifier> <points>")?;
    Ok(Command::ExpectWidth {
        identifier: args[0].clone(),
        points: number(&args[1], line, "width")?,
    })
}

/// `installed` or `missing` for the `expect-hooks` family of commands.
fn installed_or_missing(args: &[String], line: usize, name: &str) -> Result<bool, ParseError> {
    single(args, line, &format!("{name} <installed|missing>"))?;
    match args[0].as_str() {
        "installed" => Ok(true),
        "missing" => Ok(false),
        other => Err(err(
            line,
            format!("{name}: installed or missing, not {other}"),
        )),
    }
}

/// `expect-hooks <installed|missing>`
fn expect_hooks_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    let installed = installed_or_missing(args, line, "expect-hooks")?;
    Ok(Command::ExpectHooks { installed })
}

/// `expect-delegation <installed|missing>`
fn expect_delegation_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    let installed = installed_or_missing(args, line, "expect-delegation")?;
    Ok(Command::ExpectDelegation { installed })
}

/// `expect-cwd <tab> <path>`: the tab's stored working directory.
fn expect_cwd_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-cwd <tab> <path>")?;
    let tab = index(&args[0], line, "tab")?;
    Ok(Command::ExpectCwd {
        tab,
        path: args[1].clone(),
    })
}

/// `expect-samples <min> <max>`: the sampler-invocation count is within the bounds.
fn expect_samples_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-samples <min> <max>")?;
    let min = whole(&args[0], line, "min")?;
    let max = whole(&args[1], line, "max")?;
    if min > max {
        return Err(err(line, "expect-samples: min is above max"));
    }
    Ok(Command::ExpectSamples { min, max })
}

/// `expect-activity <field> <min> <max>`: one snapshot value is within the bounds.
fn expect_activity_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 3, "expect-activity <field> <min> <max>")?;
    let field = args[0].clone();
    let min = number(&args[1], line, "min")?;
    let max = number(&args[2], line, "max")?;
    if min > max {
        return Err(err(line, "expect-activity: min is above max"));
    }
    Ok(Command::ExpectActivity { field, min, max })
}

/// `scroll <delta>`: precise-delta pixels, positive scrolls down.
fn scroll_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "scroll <delta>")?;
    Ok(Command::Scroll {
        delta: number(&args[0], line, "delta")?,
    })
}

/// `activate [title]`: real click into the titled window's (or the main window's) title
/// bar, which makes macOS activate the app.
fn activate_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    let title = args
        .first()
        .map(|value| text_arg(std::slice::from_ref(value), line, "title"))
        .transpose()?;
    Ok(Command::Activate { title })
}

/// `expect-visible <identifier>`
fn expect_visible_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-visible <identifier>")?;
    Ok(Command::ExpectVisible {
        identifier: args[0].clone(),
    })
}

/// `subagent-start <id> <type> [transcript]`
fn subagent_start_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    if args.len() < 2 || args.len() > 3 {
        return Err(err(
            line,
            "usage: subagent-start <id> <type> [transcript]".to_string(),
        ));
    }
    Ok(Command::SubagentStart {
        id: args[0].clone(),
        kind: args[1].clone(),
        transcript: args.get(2).cloned(),
    })
}

/// `open-subagent <tab> <index>`
fn open_subagent_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "open-subagent <tab> <index>")?;
    Ok(Command::OpenSubagent {
        tab: index(&args[0], line, "tab")?,
        index: index(&args[1], line, "index")?,
    })
}

/// `expect-viewer <shown|hidden>`
fn expect_viewer_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-viewer <shown|hidden>")?;
    let shown = match args[0].as_str() {
        "shown" => true,
        "hidden" => false,
        other => {
            return Err(err(
                line,
                format!("expect-viewer: shown or hidden, not {other}"),
            ));
        }
    };
    Ok(Command::ExpectViewer { shown })
}

/// `expect-viewer-text <substring>`
fn expect_viewer_text_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-viewer-text <substring>")?;
    Ok(Command::ExpectViewerText {
        text: args[0].clone(),
    })
}

/// `agent-event <event>`
fn agent_event_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "agent-event <event>")?;
    Ok(Command::AgentEvent {
        event: args[0].clone(),
    })
}

/// `expect-notify <count>`
fn expect_notify_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-notify <count>")?;
    Ok(Command::ExpectNotifications(index(
        &args[0], line, "count",
    )?))
}

/// `expect-notify-delivered <count>`
fn expect_delivered_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-notify-delivered <count>")?;
    Ok(Command::ExpectDelivered(index(&args[0], line, "count")?))
}

/// `open-url <url>`
fn open_url_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "open-url <url>")?;
    Ok(Command::OpenUrl {
        url: args[0].clone(),
    })
}

/// The `on|off` (or `true|false`) words the state commands accept.
fn on_off(token: &str, line: usize) -> Result<bool, ParseError> {
    match token {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        other => Err(err(line, format!("expected on|off, got {other:?}"))),
    }
}

/// `secure-input <tab> on|off`
fn secure_input_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "secure-input <tab> on|off")?;
    let on = on_off(&args[1], line)?;
    Ok(Command::SecureInput {
        tab: index(&args[0], line, "tab")?,
        on,
    })
}

/// `expect-secure-wanted <tab> on|off`
fn expect_secure_wanted_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-secure-wanted <tab> on|off")?;
    let wanted = on_off(&args[1], line)?;
    Ok(Command::ExpectSecureWanted {
        tab: index(&args[0], line, "tab")?,
        wanted,
    })
}

/// `expect-secure-input on|off`
fn expect_secure_input_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 1, "expect-secure-input on|off")?;
    Ok(Command::ExpectSecureInput(on_off(&args[0], line)?))
}

/// `expect-find shown|hidden`
fn expect_find_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-find shown|hidden")?;
    Ok(Command::ExpectFind(window_state(&args[0], line)?))
}

/// `expect-find-text <text>`
fn expect_find_text_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-find-text <text>")?;
    Ok(Command::ExpectFindText(args[0].clone()))
}

/// `expect-find-searches <count>`
fn expect_find_searches_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-find-searches <count>")?;
    Ok(Command::ExpectFindSearches(index(&args[0], line, "count")?))
}

/// `expect-menu-enabled "<Menu>" "<Item>" <true|false>`
fn expect_menu_enabled_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(
        args,
        line,
        3,
        "expect-menu-enabled <menu> <item> <true|false>",
    )?;
    let enabled = on_off(&args[2], line)?;
    Ok(Command::ExpectMenuEnabled {
        menu: args[0].clone(),
        item: args[1].clone(),
        enabled,
    })
}

/// `expect-open-url <count>`
fn expect_open_url_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-open-url <count>")?;
    Ok(Command::ExpectOpenUrl(index(&args[0], line, "count")?))
}

/// `expect-opened <open|reveal> <substring>`: assert the external-effect seam recorded
/// a suppressed request of that kind whose target contains the substring.
fn expect_opened_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-opened <open|reveal> <substring>")?;
    let kind = match args[0].as_str() {
        "open" => "open",
        "reveal" => "reveal",
        other => {
            let message = format!("expect-opened: kind is open or reveal, not {other:?}");
            return Err(err(line, message));
        }
    };
    Ok(Command::ExpectOpened {
        kind,
        needle: args[1].clone(),
    })
}

/// `expect-badge <count>`
fn expect_badge_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-badge <count>")?;
    Ok(Command::ExpectBadge(index(&args[0], line, "count")?))
}

/// `expect-divider shown|hidden`
fn expect_divider_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-divider shown|hidden")?;
    Ok(Command::ExpectDivider(window_state(&args[0], line)?))
}

/// `expect-header-dot shown|hidden`
fn expect_header_dot_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-header-dot shown|hidden")?;
    Ok(Command::ExpectHeaderDot(window_state(&args[0], line)?))
}

/// `resize-window <width> <height>`
fn resize_window_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "resize-window <width> <height>")?;
    Ok(Command::ResizeWindow {
        width: number(&args[0], line, "width")?,
        height: number(&args[1], line, "height")?,
    })
}

/// `expect-header-dot-before-title`
fn expect_header_dot_placed_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 0, "expect-header-dot-before-title")?;
    Ok(Command::ExpectHeaderDotPlaced)
}

/// `expect-banner <text>`
fn expect_banner_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "expect-banner <text>")?;
    Ok(Command::ExpectBanner(text_arg(args, line, "text")?))
}

/// `expect-row-editable <row> <true|false>`
fn expect_row_editable_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 2, "expect-row-editable <row> <true|false>")?;
    let editing = match args[1].as_str() {
        "true" => true,
        "false" => false,
        other => return Err(err(line, format!("unknown boolean: {other}"))),
    };
    Ok(Command::ExpectRowEditable {
        row: index(&args[0], line, "row")?,
        editing,
    })
}

/// `hover-row <row>`
fn hover_row_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "hover-row <row>")?;
    Ok(Command::HoverRow(index(&args[0], line, "row")?))
}

/// `signal TERM|HUP`
fn signal_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    single(args, line, "signal TERM|HUP")?;
    let signal = match args[0].as_str() {
        "TERM" => TerminationSignal::Term,
        "HUP" => TerminationSignal::Hup,
        other => {
            return Err(err(line, format!("unknown signal: {other} (TERM or HUP)")));
        }
    };
    Ok(Command::Signal(signal))
}

/// `quit`
fn quit_cmd(args: &[String], line: usize) -> Result<Command, ParseError> {
    exactly(args, line, 0, "quit")?;
    Ok(Command::Quit)
}

/// The signature of every per-command parser.
type Parser = fn(&[String], usize) -> Result<Command, ParseError>;

/// Every command the driver accepts, with its parser (SPEC §11.4.2 and the
/// extensions documented at the top of `debug_input`).
const COMMANDS: &[(&str, Parser)] = &[
    ("wait", wait_cmd),
    ("click", click_cmd),
    ("rightclick", rightclick_cmd),
    ("move", move_cmd),
    ("drag", drag_cmd),
    ("key", key_cmd),
    ("type", type_cmd),
    ("click-row", click_row_cmd),
    ("click-title", click_title_cmd),
    ("menu-item", menu_item_cmd),
    ("expect-title", expect_title_cmd),
    ("rename-tab", rename_tab_cmd),
    ("expect-pinned", expect_pinned_cmd),
    ("expect-tab-color", expect_tab_color_cmd),
    ("expect-tab-order", expect_tab_order_cmd),
    ("expect-header-title", expect_header_title_cmd),
    ("expect-notice", expect_notice_cmd),
    ("expect-cwd", expect_cwd_cmd),
    ("expect-focus", expect_focus_cmd),
    ("expect-close", expect_close_cmd),
    ("expect-tabs", expect_tabs_cmd),
    ("expect-sidebar", expect_sidebar_cmd),
    ("set-agent-kind", set_agent_kind_cmd),
    ("expect-agent-kind", expect_agent_kind_cmd),
    ("job-fake", job_fake_cmd),
    ("expect-job-state", expect_job_state_cmd),
    ("expect-job-folder", expect_job_folder_cmd),
    ("target-window", target_window_cmd),
    ("click-id", click_id_cmd),
    ("set-switch", set_switch_cmd),
    ("set-segment", set_segment_cmd),
    ("select-popup", select_popup_cmd),
    ("set-stepper", set_stepper_cmd),
    ("expect-config", expect_config_cmd),
    ("expect-config-text", expect_config_text_cmd),
    ("expect-override-theme", expect_override_cmd),
    ("expect-theme-bg", expect_theme_bg_cmd),
    ("expect-appearance", expect_appearance_cmd),
    ("expect-surface-scheme", expect_surface_scheme_cmd),
    ("expect-window", expect_window_cmd),
    ("expect-key-window", expect_key_window_cmd),
    ("expect-main-window", expect_main_window_cmd),
    ("expect-enabled", expect_enabled_cmd),
    ("expect-row-height", expect_row_height_cmd),
    ("expect-frame", expect_frame_cmd),
    ("expect-width", expect_width_cmd),
    ("expect-hooks", expect_hooks_cmd),
    ("expect-delegation", expect_delegation_cmd),
    ("subagent-start", subagent_start_cmd),
    ("open-subagent", open_subagent_cmd),
    ("expect-viewer", expect_viewer_cmd),
    ("expect-viewer-text", expect_viewer_text_cmd),
    ("mark-samples", mark_samples_cmd),
    ("expect-samples-since", expect_samples_since_cmd),
    ("expect-samples", expect_samples_cmd),
    ("expect-activity", expect_activity_cmd),
    ("scroll", scroll_cmd),
    ("expect-visible", expect_visible_cmd),
    ("activate", activate_cmd),
    ("open-url", open_url_cmd),
    ("expect-open-url", expect_open_url_cmd),
    ("expect-opened", expect_opened_cmd),
    ("secure-input", secure_input_cmd),
    ("expect-secure-wanted", expect_secure_wanted_cmd),
    ("expect-secure-input", expect_secure_input_cmd),
    ("expect-find", expect_find_cmd),
    ("expect-find-text", expect_find_text_cmd),
    ("expect-find-searches", expect_find_searches_cmd),
    ("expect-menu-enabled", expect_menu_enabled_cmd),
    ("agent-event", agent_event_cmd),
    ("expect-notify", expect_notify_cmd),
    ("expect-notify-delivered", expect_delivered_cmd),
    ("expect-badge", expect_badge_cmd),
    ("expect-divider", expect_divider_cmd),
    ("expect-header-dot", expect_header_dot_cmd),
    ("expect-switch", expect_switch_cmd),
    ("hover-row", hover_row_cmd),
    ("expect-row-editable", expect_row_editable_cmd),
    ("expect-banner", expect_banner_cmd),
    ("resize-window", resize_window_cmd),
    (
        "expect-header-dot-before-title",
        expect_header_dot_placed_cmd,
    ),
    ("signal", signal_cmd),
    ("quit", quit_cmd),
];

/// Parse one tokenized line by dispatching to the per-command parsers above.
fn command(line: usize, tokens: &[String]) -> Result<Command, ParseError> {
    let name = tokens[0].as_str();
    for (known, parse) in COMMANDS {
        if *known == name {
            return parse(&tokens[1..], line);
        }
    }
    Err(err(line, format!("unknown command: {name}")))
}

/// Parse a whole script. The first broken line wins.
pub fn parse_script(text: &str) -> Result<Vec<Command>, ParseError> {
    let lines = tokenize(text)?;
    let mut commands = Vec::with_capacity(lines.len());
    for (line, tokens) in lines {
        commands.push(command(line, &tokens)?);
    }
    Ok(commands)
}

#[cfg(test)]
mod tests;
