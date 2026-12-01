//! Flaude's own settings (SPEC §8.2): `~/.config/flaude/config.toml`.
//!
//! Terminal appearance (fonts, theme, cursor, …) stays in Ghostty's config; this file only holds
//! app behaviour, sidebar options, notifications and keybinds. An invalid file yields defaults
//! plus an error message that the UI shows in a banner (SPEC §8.2.2). Pure data and parsing:
//! no AppKit here.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnExit {
    #[default]
    Banner,
    Close,
    Restart,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseLastTab {
    #[default]
    NewTab,
    CloseWindow,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct General {
    pub restore_tabs: bool,
    /// Keep Claude Code's Flaude hooks installed (SPEC §3.8.5).
    pub install_hooks: bool,
    pub on_exit: OnExit,
    pub close_last_tab: CloseLastTab,
    pub confirm_close_busy: bool,
    pub default_cwd: String,
}

impl Default for General {
    fn default() -> Self {
        General {
            restore_tabs: true,
            install_hooks: true,
            on_exit: OnExit::Banner,
            close_last_tab: CloseLastTab::NewTab,
            confirm_close_busy: true,
            default_cwd: "~".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct SidebarOptions {
    pub width: f64,
    pub show_cwd: bool,
    pub compact: bool,
    pub vibrancy: bool,
    /// Agent activity replaces the path in the subtitle while an agent runs (SPEC §3.8.3).
    pub agent_activity: bool,
    /// Show sub-agent rows under their parent tab (SPEC §3.9.4).
    pub show_subagents: bool,
    /// Detect agent CLIs from the tab's foreground process, no hooks needed (SPEC §3.10.5).
    pub detect_agents: bool,
    /// Experimental (SPEC §3.13.1): read working/idle from a detected agent's title spinner
    /// when the tab has no hook data.
    pub title_status: bool,
    /// Show each tab's palette hue: accent bar, row tint and header dot (SPEC §3.16.4).
    pub tab_colors: bool,
}

impl Default for SidebarOptions {
    fn default() -> Self {
        SidebarOptions {
            width: crate::theme::SIDEBAR_WIDTH,
            show_cwd: true,
            compact: false,
            vibrancy: false,
            agent_activity: true,
            show_subagents: true,
            detect_agents: true,
            title_status: false,
            tab_colors: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub enabled: bool,
    pub sound: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Notifications {
            enabled: true,
            sound: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GhosttySection {
    /// A Flaude-specific Ghostty config, layered after the user's own.
    pub extra_config: Option<String>,
}

/// How the app answers "light or dark?" (SPEC §3.14.3). `System` follows macOS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

impl AppearanceMode {
    /// Anything the config does not spell as `light`/`dark` reads as `system`.
    pub fn from_config(raw: &str) -> AppearanceMode {
        match raw {
            "light" => AppearanceMode::Light,
            "dark" => AppearanceMode::Dark,
            _ => AppearanceMode::System,
        }
    }

    pub fn as_config(self) -> &'static str {
        match self {
            AppearanceMode::System => "system",
            AppearanceMode::Light => "light",
            AppearanceMode::Dark => "dark",
        }
    }
}

/// `[appearance]` (SPEC §3.14.4). `mode` stays the raw string so an unknown value can be
/// reported as a notice while the app runs on `system` ([`Appearance::mode`]). The
/// obsolete `custom_themes` key is not a field any more: old files keep loading (unknown
/// keys are tolerated), the key is ignored and never rewritten (SPEC §3.14.4).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub mode: String,
    pub light_theme: Option<String>,
    pub dark_theme: Option<String>,
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance {
            mode: AppearanceMode::System.as_config().to_string(),
            light_theme: None,
            dark_theme: None,
        }
    }
}

impl Appearance {
    /// The validated mode (unknown values fall back to `system`).
    pub fn mode(&self) -> AppearanceMode {
        AppearanceMode::from_config(&self.mode)
    }
}

/// The `theme` value the user's Ghostty config resolves to, split into its light and dark
/// halves: `X`, `light:X`, `dark:Y` or `light:X,dark:Y` (Ghostty's own syntax).
pub fn parse_theme_spec(spec: &str) -> (Option<String>, Option<String>) {
    let mut light = None;
    let mut dark = None;
    for part in spec.split(',') {
        let part = part.trim();
        // Ghostty also accepts `dark : bar` (space before the colon).
        let (role, name) = match part.split_once(':') {
            Some((role, name)) => (role.trim(), name.trim()),
            None => ("", part),
        };
        match role {
            "light" => light = Some(name.to_string()),
            "dark" => dark = Some(name.to_string()),
            _ if !part.is_empty() => {
                light = Some(part.to_string());
                dark = light.clone();
            }
            _ => {}
        }
    }
    (light, dark)
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub sidebar: SidebarOptions,
    pub appearance: Appearance,
    pub notifications: Notifications,
    pub keybinds: BTreeMap<String, String>,
    pub ghostty: GhosttySection,
}

/// A parsed config plus what went wrong, if anything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub config: Config,
    /// Human-readable problem (shown in a banner), naming the line and key. For a bad value
    /// the config still holds every other setting; for a syntax error it is the defaults.
    pub error: Option<String>,
    /// Non-fatal findings (unknown appearance mode, …); the config still applies.
    pub notices: Vec<String>,
}

/// `~` and `~/rest` relative to `home`; anything else unchanged.
fn expand_tilde(raw: &str, home: &std::path::Path) -> PathBuf {
    let Some(rest) = raw.strip_prefix('~') else {
        return PathBuf::from(raw);
    };
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() {
        home.to_path_buf()
    } else {
        home.join(rest)
    }
}

/// The commented template written when "Open config file" runs with no `config.toml`.
/// Every key stays commented, so the file changes nothing until the user uncomments a line
/// (the parsed defaults are exactly the values shown).
pub const TEMPLATE: &str = r#"# Flaude settings.
# Uncomment a line to change it; every key is optional and defaults to the value shown.
# A wrong value costs only that setting (a notice names the line and key); a syntax error
# falls back to all defaults.
# See docs/REFERENCE.md (Configuration) for the full documentation.

#[general]
#restore_tabs = true
# Add Flaude's hooks to Claude Code's settings.json when they are missing (a backup is
# written first); this is what makes agent status and sub-agent rows work. It also adds
# Flaude's delegation instructions to Claude Code's CLAUDE.md and, once, a [workers] line
# for each coding-agent CLI found on PATH.
#install_hooks = true
#on_exit = "banner"            # banner | close | restart
#close_last_tab = "new_tab"    # new_tab | close_window
#confirm_close_busy = true
#default_cwd = "~"

#[sidebar]
#width = 232                   # 168-320, points
#show_cwd = true
#compact = false
#vibrancy = false
#agent_activity = true         # agent activity replaces the path in the subtitle while it runs
#show_subagents = true         # sub-agents as nested rows under their tab while they run
#detect_agents = true          # mark tabs that run claude/codex/gemini/... without hooks
#title_status = false          # experimental: working/idle from a detected agent's title spinner

#[notifications]
#enabled = true
#sound = false

#[appearance]
#mode = "system"               # system | light | dark
#light_theme = ""
#dark_theme = ""

#[workers]
# Harness templates for `flaude-ctl spawn` (SPEC §3.19.2): one key per harness name, the
# value is a shell command whose {prompt} becomes the task text.
#opencode = "opencode run {prompt}"

#[jobs]
#max_running = 5               # at most this many worker jobs run at once (SPEC §3.19.5)

#[keybinds]
#new_tab = "cmd+t"             # any action, e.g. toggle_sidebar = "cmd+b"

#[ghostty]
#extra_config = "~/.config/flaude/ghostty.conf"
"#;

/// Create `path` with `text`, owner-only, refusing to replace whatever appeared in between.
fn write_private_new(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(text.as_bytes())
}

/// How many bad lines one parse skips before it gives up and uses the defaults.
const MAX_SKIPPED_LINES: usize = 16;

/// One offending line and the text without it.
struct BadLine {
    /// Line number in the user's file.
    line: usize,
    message: String,
    without_line: String,
}

/// 1-based line number of byte offset `at` in `text`.
fn line_number(text: &str, at: usize) -> usize {
    let end = at.min(text.len());
    text[..end].bytes().filter(|byte| *byte == b'\n').count() + 1
}

/// The `key = value` line a type error points at, as a message and the text without it.
/// `None` when the error has no span, the span is not on a single-line `key = value`, or
/// removing the line would break the TOML (a multi-line value).
fn blame_line(working: &str, removed: &[usize], error: &toml::de::Error) -> Option<BadLine> {
    let span = error.span()?;
    let start = span.start.min(working.len());
    let line_start = working[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = working[start..]
        .find('\n')
        .map_or(working.len(), |index| start + index);
    let line = &working[line_start..line_end];
    let (key, _) = line.split_once('=')?;
    let key = key.trim();
    if key.is_empty() || key.starts_with('[') {
        return None;
    }
    let mut without_line = String::with_capacity(working.len());
    without_line.push_str(&working[..line_start]);
    without_line.push_str(&working[(line_end + 1).min(working.len())..]);
    if without_line.parse::<toml::Table>().is_err() {
        return None;
    }
    let table = table_before(working, line_start);
    let path = match table {
        Some(table) => format!("{table}.{key}"),
        None => key.to_string(),
    };
    let number = original_number(line_number(working, line_start), removed);
    Some(BadLine {
        line: number,
        message: format!(
            "config.toml line {number}: {path}: {}; using the default",
            error.message()
        ),
        without_line,
    })
}

/// The `[table]` header above byte offset `at`, if any.
fn table_before(text: &str, at: usize) -> Option<String> {
    text[..at]
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with('[') && line.ends_with(']'))
        .map(|line| {
            line.trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string()
        })
}

/// Line number in the user's file of line `working_line` of the text that remains after the
/// lines in `removed` (original numbers, ascending) were skipped.
fn original_number(working_line: usize, removed: &[usize]) -> usize {
    let mut number = working_line;
    for line in removed {
        if *line <= number {
            number += 1;
        }
    }
    number
}

impl Config {
    /// Parse TOML text. A syntax error falls back to all defaults with a message naming the
    /// line. A value of the wrong type or out of range costs only its own setting: the
    /// offending line is skipped (that key keeps its default), every other key applies, and
    /// the message names the line and the key (SPEC §3.14.6f). Unknown keys are tolerated
    /// (the settings writer must preserve them, SPEC §3.14.5) and an unknown appearance mode
    /// falls back to `system` with a notice.
    pub fn parse(text: &str) -> Loaded {
        let mut working = text.to_string();
        let mut removed: Vec<usize> = Vec::new();
        let mut skipped = Vec::new();
        loop {
            match toml::from_str::<Config>(&working) {
                Ok(config) => return Self::accepted(config, skipped),
                Err(error) => match blame_line(&working, &removed, &error) {
                    Some(bad) if skipped.len() < MAX_SKIPPED_LINES => {
                        removed.push(bad.line);
                        removed.sort_unstable();
                        working = bad.without_line;
                        skipped.push(bad.message);
                    }
                    _ => return Self::rejected(&working, &removed, &error, skipped),
                },
            }
        }
    }

    /// The parsed config with its range fixes, plus what was skipped on the way.
    fn accepted(mut config: Config, skipped: Vec<String>) -> Loaded {
        // A non-finite width (TOML `nan`) passes `clamp` unchanged: the default.
        if !config.sidebar.width.is_finite() {
            config.sidebar.width = crate::theme::SIDEBAR_WIDTH;
        }
        config.sidebar.width = config.sidebar.width.clamp(
            crate::theme::SIDEBAR_MIN_WIDTH,
            crate::theme::SIDEBAR_MAX_WIDTH,
        );
        let notices = config.validate();
        let error = if skipped.is_empty() {
            None
        } else {
            Some(skipped.join("; "))
        };
        Loaded {
            config,
            notices,
            error,
        }
    }

    /// Nothing usable: a syntax error, or an error with no line to blame.
    fn rejected(
        working: &str,
        removed: &[usize],
        error: &toml::de::Error,
        skipped: Vec<String>,
    ) -> Loaded {
        let place = error
            .span()
            .map(|span| {
                let line = line_number(working, span.start);
                format!(" line {}", original_number(line, removed))
            })
            .unwrap_or_default();
        let mut message = format!("config.toml{place}: {}", error.message());
        if !skipped.is_empty() {
            message = format!("{}; {message}", skipped.join("; "));
        }
        Loaded {
            config: Config::default(),
            error: Some(message),
            notices: Vec::new(),
        }
    }

    /// Non-fatal findings; the config still applies as read.
    fn validate(&self) -> Vec<String> {
        let mut notices = Vec::new();
        let raw = self.appearance.mode.trim();
        if !raw.is_empty() && !matches!(raw, "system" | "light" | "dark") {
            notices.push(format!(
                "appearance.mode: unknown value \"{raw}\", using \"system\""
            ));
        }
        notices
    }

    /// The default location, or `FLAUDE_CONFIG`.
    pub fn path() -> PathBuf {
        if let Some(path) = std::env::var_os("FLAUDE_CONFIG") {
            return PathBuf::from(path);
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        home.join(".config/flaude/config.toml")
    }

    /// Make sure `path` names a file, so "Open config file" has something to open: a fresh
    /// install (or a deleted file) would otherwise send LaunchServices after nothing. A
    /// missing file is created — with its directory — from the commented [`TEMPLATE`],
    /// private to the user like every other Flaude write. A file or symlink already at the
    /// path is never touched.
    pub fn ensure_exists(path: &Path) -> std::io::Result<()> {
        if path.symlink_metadata().is_ok() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_private_new(path, TEMPLATE)
    }

    /// Read the config file. A missing file is not an error.
    pub fn load() -> Loaded {
        let path = Config::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => Config::parse(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Loaded::default(),
            Err(error) => Loaded {
                config: Config::default(),
                error: Some(format!("{}: {error}", path.display())),
                notices: Vec::new(),
            },
        }
    }

    /// `default_cwd` with `~` expanded.
    pub fn default_cwd(&self) -> PathBuf {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        expand_tilde(&self.general.default_cwd, &home)
    }

    /// The Flaude-specific Ghostty config path with `~` expanded.
    pub fn ghostty_extra_config(&self) -> Option<PathBuf> {
        let raw = self.ghostty.extra_config.as_deref()?;
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        Some(expand_tilde(raw, &home))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_is_all_defaults() {
        let loaded = Config::parse("");
        assert_eq!(loaded.config, Config::default());
        assert!(loaded.error.is_none());
        assert!(loaded.config.general.restore_tabs);
        assert_eq!(loaded.config.general.on_exit, OnExit::Banner);
    }

    #[test]
    fn spec_example_parses() {
        let text = r#"
            [general]
            restore_tabs = false
            on_exit = "restart"
            close_last_tab = "close_window"
            confirm_close_busy = false
            default_cwd = "~/code"

            [sidebar]
            width = 240
            compact = true

            [notifications]
            sound = true

            [keybinds]
            new_tab = "cmd+shift+n"

            [ghostty]
            extra_config = "~/.config/flaude/ghostty.conf"
        "#;
        let loaded = Config::parse(text);
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        let config = loaded.config;
        assert!(!config.general.restore_tabs);
        assert_eq!(config.general.on_exit, OnExit::Restart);
        assert_eq!(config.general.close_last_tab, CloseLastTab::CloseWindow);
        assert_eq!(config.sidebar.width, 240.0);
        assert!(config.sidebar.compact && config.sidebar.show_cwd);
        assert!(config.sidebar.agent_activity);
        assert!(config.notifications.enabled && config.notifications.sound);
        assert_eq!(config.keybinds["new_tab"], "cmd+shift+n");
        assert!(
            config
                .ghostty_extra_config()
                .unwrap()
                .ends_with(".config/flaude/ghostty.conf")
        );
    }

    #[test]
    fn invalid_value_falls_back_with_message() {
        let loaded = Config::parse("[general]\non_exit = \"explode\"\n");
        assert_eq!(loaded.config, Config::default());
        let message = loaded.error.unwrap();
        assert!(message.contains("config.toml line 2"), "{message}");
        assert!(message.contains("general.on_exit"), "{message}");
    }

    #[test]
    fn one_bad_value_costs_only_its_own_setting() {
        let text =
            "[general]\nrestore_tabs = false\n[sidebar]\ncompact = \"yes\"\nshow_cwd = false\n";
        let loaded = Config::parse(text);
        let message = loaded.error.clone().unwrap();
        assert!(message.contains("line 4"), "{message}");
        assert!(message.contains("sidebar.compact"), "{message}");
        assert!(
            !loaded.config.general.restore_tabs,
            "valid keys before the bad line apply"
        );
        assert!(
            !loaded.config.sidebar.show_cwd,
            "valid keys after the bad line apply"
        );
        assert!(
            !loaded.config.sidebar.compact,
            "the bad key keeps its default"
        );
    }

    #[test]
    fn several_bad_values_each_report_their_original_line() {
        let text = "[sidebar]\ncompact = 1\nshow_cwd = false\nwidth = \"wide\"\n";
        let loaded = Config::parse(text);
        let message = loaded.error.unwrap();
        assert!(
            message.contains("line 2") && message.contains("sidebar.compact"),
            "{message}"
        );
        assert!(
            message.contains("line 4") && message.contains("sidebar.width"),
            "{message}"
        );
        assert!(!loaded.config.sidebar.show_cwd);
    }

    #[test]
    fn a_syntax_error_names_its_line_and_uses_the_defaults() {
        let loaded = Config::parse("[general]\nrestore_tabs = false\n[sidebar\n");
        assert_eq!(loaded.config, Config::default());
        let message = loaded.error.unwrap();
        assert!(message.contains("line 3"), "{message}");
    }

    #[test]
    fn unknown_keys_are_tolerated() {
        // The settings writer must preserve unknown keys (SPEC §3.14.5), so they cannot make
        // the file unusable: only syntax and type errors do.
        let loaded = Config::parse("[general]\nbogus = 1\n[nonsense]\nx = \"y\"\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(loaded.config.general.restore_tabs);
        let bad = Config::parse("[sidebar]\ncompact = \"yes\"\n");
        assert!(bad.error.is_some());
        assert!(!bad.config.sidebar.compact);
    }

    #[test]
    fn worker_and_jobs_tables_are_accepted_without_a_notice() {
        // `[workers]` and `[jobs]` (SPEC §3.19) belong to `flaude-ctl`; the app does not
        // read them, so any content is an unknown table: tolerated, never a notice.
        let text = "[workers]\nopencode = \"opencode run {prompt}\"\n\n[jobs]\nmax_running = 2\n";
        let loaded = Config::parse(text);
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
        assert!(loaded.config == Config::default());
    }

    #[test]
    fn a_bad_value_in_the_worker_tables_is_still_tolerated() {
        // A type the app would refuse on its own keys cannot matter here: the tables are
        // not the app's, and refusing the line would rewrite the user's file.
        let text = "[workers]\nbroken = 7\n[jobs]\nmax_running = \"many\"\n";
        let loaded = Config::parse(text);
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
    }

    #[test]
    fn the_template_names_both_worker_tables() {
        assert!(TEMPLATE.contains("#[workers]"));
        assert!(TEMPLATE.contains("#[jobs]"));
        assert!(TEMPLATE.contains("#opencode = \"opencode run {prompt}\""));
        assert!(TEMPLATE.contains("#max_running = 5"));
    }

    #[test]
    fn appearance_defaults_and_values() {
        let loaded = Config::parse(
            "[appearance]\nmode = \"dark\"\nlight_theme = \"Catppuccin Latte\"\ndark_theme = \"Catppuccin Mocha\"\n",
        );
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        let appearance = &loaded.config.appearance;
        assert_eq!(appearance.mode(), AppearanceMode::Dark);
        assert_eq!(appearance.light_theme.as_deref(), Some("Catppuccin Latte"));
        assert_eq!(appearance.dark_theme.as_deref(), Some("Catppuccin Mocha"));
        assert_eq!(Appearance::default().mode(), AppearanceMode::System);
        assert_eq!(Appearance::default().light_theme, None);
    }

    #[test]
    fn obsolete_custom_themes_key_still_loads() {
        // `custom_themes` was removed from the schema (SPEC §3.14.4): files that still
        // carry it keep loading, the key is ignored and never rewritten.
        let loaded = Config::parse("[appearance]\ncustom_themes = true\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert_eq!(loaded.config.appearance, Appearance::default());
    }

    #[test]
    fn unknown_mode_falls_back_to_system_with_a_notice() {
        let loaded = Config::parse("[appearance]\nmode = \"sepia\"\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert_eq!(loaded.config.appearance.mode(), AppearanceMode::System);
        assert_eq!(loaded.notices.len(), 1);
        assert!(loaded.notices[0].contains("sepia"));
        // an absent or empty mode is simply the default, not a notice
        assert!(Config::parse("").notices.is_empty());
        assert!(
            Config::parse("[appearance]\nmode = \"\"\n")
                .notices
                .is_empty()
        );
    }

    #[test]
    fn theme_specs_split_into_light_and_dark() {
        assert_eq!(
            parse_theme_spec("Catppuccin Mocha"),
            (
                Some("Catppuccin Mocha".into()),
                Some("Catppuccin Mocha".into())
            )
        );
        assert_eq!(
            parse_theme_spec("light:Rose Pine Dawn,dark:Rose Pine"),
            (Some("Rose Pine Dawn".into()), Some("Rose Pine".into()))
        );
        assert_eq!(
            parse_theme_spec(" light:foo,  dark : bar "),
            (Some("foo".into()), Some("bar".into()))
        );
        assert_eq!(parse_theme_spec(""), (None, None));
    }

    #[test]
    fn syntax_error_falls_back() {
        let loaded = Config::parse("[general\n");
        assert_eq!(loaded.config, Config::default());
        assert!(loaded.error.is_some());
    }

    #[test]
    fn agent_activity_can_be_turned_off() {
        let loaded = Config::parse("[sidebar]\nagent_activity = false\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(!loaded.config.sidebar.agent_activity);
        assert!(Config::parse("").config.sidebar.agent_activity);
    }

    #[test]
    fn agent_detection_can_be_turned_off() {
        let loaded = Config::parse("[sidebar]\ndetect_agents = false\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(!loaded.config.sidebar.detect_agents);
        assert!(Config::parse("").config.sidebar.detect_agents);
    }

    #[test]
    fn title_status_is_off_by_default_and_can_be_switched_on() {
        let loaded = Config::parse("[sidebar]\ntitle_status = true\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(loaded.config.sidebar.title_status);
        assert!(!Config::parse("").config.sidebar.title_status);
    }

    #[test]
    fn tab_colours_can_be_switched_off() {
        let loaded = Config::parse("[sidebar]\ntab_colors = false\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(!loaded.config.sidebar.tab_colors);
        assert!(Config::parse("").config.sidebar.tab_colors);
    }

    #[test]
    fn subagent_rows_can_be_hidden() {
        let loaded = Config::parse("[sidebar]\nshow_subagents = false\n");
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert!(!loaded.config.sidebar.show_subagents);
        assert!(Config::parse("").config.sidebar.show_subagents);
    }

    #[test]
    fn sidebar_default_width_matches_the_spec() {
        // SPEC §3.7.4: the glyph gutter (§3.8.2) widened the default from 200 to 232.
        assert_eq!(crate::theme::SIDEBAR_WIDTH, 232.0);
        assert_eq!(Config::default().sidebar.width, crate::theme::SIDEBAR_WIDTH);
    }

    #[test]
    fn a_non_finite_sidebar_width_is_the_default() {
        for raw in ["nan", "inf", "-inf"] {
            assert_eq!(
                Config::parse(&format!("[sidebar]\nwidth = {raw}\n"))
                    .config
                    .sidebar
                    .width,
                crate::theme::SIDEBAR_WIDTH,
                "width = {raw}"
            );
        }
    }

    #[test]
    fn sidebar_width_is_clamped() {
        assert_eq!(
            Config::parse("[sidebar]\nwidth = 1000\n")
                .config
                .sidebar
                .width,
            320.0
        );
        assert_eq!(
            Config::parse("[sidebar]\nwidth = 10\n")
                .config
                .sidebar
                .width,
            168.0
        );
    }

    #[test]
    fn default_cwd_expands_tilde() {
        let mut config = Config::default();
        config.general.default_cwd = "~/code".into();
        assert!(config.default_cwd().ends_with("code"));
        config.general.default_cwd = "~".into();
        let home = std::env::var("HOME").unwrap_or_default();
        assert_eq!(config.default_cwd(), PathBuf::from(home));
        config.general.default_cwd = "/srv".into();
        assert_eq!(config.default_cwd(), PathBuf::from("/srv"));
    }

    #[test]
    fn ensure_exists_creates_the_file_from_the_template() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flaude/config.toml");
        Config::ensure_exists(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("#[sidebar]"),
            "expected the template, got {text:?}"
        );
        assert!(text.contains("#width = 232"));
        // the file parses as TOML (all comments) and changes nothing
        assert_eq!(Config::parse(&text).config, Config::default());
        // owner-only, like every other Flaude write
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // a second call keeps the file as it is
        std::fs::write(&path, "# mine\n").unwrap();
        Config::ensure_exists(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# mine\n");
    }

    #[test]
    fn ensure_exists_never_touches_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere.toml");
        std::fs::write(&target, "# real\n").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        Config::ensure_exists(&link).unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "# real\n");
    }
}
