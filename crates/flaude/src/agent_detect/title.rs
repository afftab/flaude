//! Titles and marks of agent tabs (SPEC §3.8.1, §3.10.3, §3.10.4, §3.13.1): pure functions
//! over data the store already holds, so the row, the window title and `flaude-ctl tab list`
//! agree.

use flaude_proto::{AgentKind, AgentPhase};
use std::borrow::Cow;
use std::path::Path;

/// Longest title kept, counted in characters (SPEC §3.8.1).
pub const MAX_TITLE_CHARS: usize = 120;

/// Status glyphs agents put in front of their terminal title (SPEC §3.10.3). The geometric
/// circles `○ … ◗` (U+25CB..U+25D7: the half- and quarter-filled circles Claude Code uses
/// for a background task, `◐ ◑ ◒ ◓`, among them) are stripped as a range.
const LEADING_GLYPHS: &[char] = &['✢', '✳', '✻', '✽', '✶', '⏺', '·'];

/// Titles that are only the agent's generic name say nothing about the session
/// (SPEC §3.10.3), lowercase.
const GENERIC_TITLES: &[&str] = &[
    "claude code",
    "claude",
    "codex",
    "gemini cli",
    "gemini",
    "opencode",
    "aider",
    "amp",
];

fn is_status_glyph(c: char) -> bool {
    LEADING_GLYPHS.contains(&c)
        || ('\u{2800}'..='\u{28FF}').contains(&c)
        || ('\u{25CB}'..='\u{25D7}').contains(&c)
}

/// `\d+(\.\d+){1,3}`: two to four groups of ASCII digits separated by dots, nothing else.
/// The native Claude Code install prints its version number as the title.
fn is_version_number(text: &str) -> bool {
    let digits = |group: &str| !group.is_empty() && group.bytes().all(|b| b.is_ascii_digit());
    let groups: Vec<&str> = text.split('.').collect();
    (2..=4).contains(&groups.len()) && groups.iter().all(|group| digits(group))
}

/// Characters that must never reach a title: bidi overrides and isolates (they reorder or
/// hide what follows), zero-width marks, and the Unicode line/paragraph separators.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// The text of a title with its whitespace controls and invisibles dealt with: a tab,
/// newline or carriage return (a title set from a multi-line string) becomes one space, so
/// "Fix\nbug" reads as "Fix bug" and not "Fixbug"; runs collapse; other controls and
/// invisible characters are dropped.
pub fn sanitize_title_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for c in raw.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{0B}' | '\u{0C}') {
            pending_space = !out.is_empty();
            continue;
        }
        if c.is_control() || is_invisible(c) {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    out
}

/// Clean an agent's terminal title (SPEC §3.10.3): whitespace controls become spaces, other
/// control and invisible characters, the leading status glyphs and surrounding whitespace
/// are dropped; `None` when nothing but a generic name or a bare version number is left. At
/// most [`MAX_TITLE_CHARS`] characters.
pub fn clean_terminal_title(raw: &str) -> Option<String> {
    let sanitized = sanitize_title_text(raw);
    let stripped = sanitized.trim_start_matches(|c: char| c.is_whitespace() || is_status_glyph(c));
    let trimmed = stripped.trim_end();
    let generic = GENERIC_TITLES.contains(&trimmed.to_ascii_lowercase().as_str());
    if trimmed.is_empty() || generic || is_version_number(trimmed) {
        return None;
    }
    Some(trimmed.chars().take(MAX_TITLE_CHARS).collect())
}

/// The working-directory basename, `shell` when the path has none (SPEC §3.8.1).
pub fn cwd_title(cwd: &Path) -> Cow<'_, str> {
    match cwd.file_name() {
        Some(name) => name.to_string_lossy(),
        None => Cow::Borrowed("shell"),
    }
}

/// The title a tab shows (SPEC §3.8.1, §3.10.3): the user's rename, else the hook session
/// title, else the terminal title, else the working-directory basename. While an agent is
/// known the terminal title is cleaned; when nothing is left of it the basename shows.
pub fn resolve_title<'a>(
    custom: Option<&'a str>,
    session_title: Option<&'a str>,
    kind: AgentKind,
    terminal_title: &'a str,
    cwd: &'a Path,
) -> Cow<'a, str> {
    if let Some(custom) = custom {
        return Cow::Borrowed(custom);
    }
    if let Some(session) = session_title {
        return Cow::Borrowed(session);
    }
    if kind != AgentKind::Shell {
        return match clean_terminal_title(terminal_title) {
            Some(title) => Cow::Owned(title),
            None => cwd_title(cwd),
        };
    }
    Cow::Borrowed(terminal_title)
}

/// The working/idle hint a raw terminal title carries (SPEC §3.13.1, community-reported and
/// therefore off by default): a braille spinner as first character means the agent is
/// `Working`, a leading `✳` (or any other status glyph) means `Idle`, and a title without a
/// status glyph says nothing (`None`). Whether the hint applies at all is decided by
/// [`shown_phase`]; a `None` there counts as `Idle`.
pub fn title_status_hint(raw: &str) -> Option<AgentPhase> {
    let first = raw.trim_start().chars().next()?;
    if !is_status_glyph(first) {
        return None;
    }
    let spinning = ('\u{2800}'..='\u{28FF}').contains(&first);
    Some(if spinning {
        AgentPhase::Working
    } else {
        AgentPhase::Idle
    })
}

/// The phase a tab shows (SPEC §3.13.1). Hook data always wins while a hook session is
/// active. Otherwise the title hint applies only when `title_status` is on and an agent is
/// detected in the tab; anything else is `Idle`. `raw_title` is read only when the hint
/// applies, so the common path never looks at the title.
pub fn shown_phase(
    hook_session: bool,
    hook_phase: AgentPhase,
    title_status: bool,
    detected: AgentKind,
    raw_title: impl FnOnce() -> String,
) -> AgentPhase {
    if hook_session {
        return hook_phase;
    }
    if title_status && detected != AgentKind::Shell {
        return title_status_hint(&raw_title()).unwrap_or(AgentPhase::Idle);
    }
    AgentPhase::Idle
}

/// The agent kind a row shows (SPEC §3.10.4): the hook-reported kind while a hook session
/// is active, otherwise the detected kind.
pub fn merge_kind(hook: AgentKind, detected: AgentKind) -> AgentKind {
    if hook == AgentKind::Shell {
        detected
    } else {
        hook
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(raw: &str) -> Option<String> {
        clean_terminal_title(raw)
    }

    #[test]
    fn leading_status_glyphs_are_stripped() {
        assert_eq!(cleaned("✳ Claude Code").as_deref(), None);
        assert_eq!(
            cleaned("⠂ Fix flaky tests").as_deref(),
            Some("Fix flaky tests")
        );
        assert_eq!(
            cleaned("⠙ Fix flaky tests").as_deref(),
            Some("Fix flaky tests")
        );
        assert_eq!(cleaned("⣿ Render docs").as_deref(), Some("Render docs"));
        assert_eq!(cleaned("✻ Write tests").as_deref(), Some("Write tests"));
        assert_eq!(cleaned("✽ ⏺●○◐ · Review").as_deref(), Some("Review"));
        // trailing glyphs stay: they are part of the text
        assert_eq!(
            cleaned("⠂ Fix flaky tests ●").as_deref(),
            Some("Fix flaky tests ●")
        );
    }

    /// Claude Code 2.1.x puts a half-filled circle in front of the title while a background
    /// task runs (`◑ Repo scan subagent`); every quarter and half circle must go, not only `◐`.
    #[test]
    fn the_background_task_circles_are_stripped_too() {
        for glyph in ['◐', '◑', '◒', '◓', '◔', '◕', '◌'] {
            let title = format!("{glyph} Repo scan subagent");
            assert_eq!(
                cleaned(&title).as_deref(),
                Some("Repo scan subagent"),
                "{glyph}"
            );
        }
        assert_eq!(
            cleaned("✢ Plan the migration").as_deref(),
            Some("Plan the migration")
        );
    }

    #[test]
    fn generic_names_count_as_empty() {
        for raw in [
            "Claude Code",
            "claude",
            "CLAUDE",
            "Codex",
            "codex",
            "Gemini CLI",
            "✳ Claude Code",
            "  ✻  claude  ",
            "⏺ Codex",
        ] {
            assert_eq!(cleaned(raw), None, "{raw:?}");
        }
        assert_eq!(cleaned(""), None);
        assert_eq!(cleaned("   "), None);
        assert_eq!(cleaned("✻"), None);
    }

    #[test]
    fn bare_version_numbers_count_as_empty() {
        for raw in [
            "2.1.330",
            "✳ 2.1.330",
            "0.154.0",
            "⠋ 1.2.3.4",
            "2.1",
            "10.0",
        ] {
            assert_eq!(cleaned(raw), None, "{raw:?}");
        }
        // anything beyond a bare version number is still a title
        assert_eq!(cleaned("v2.1.330").as_deref(), Some("v2.1.330"));
        assert_eq!(cleaned("2.1.330-beta").as_deref(), Some("2.1.330-beta"));
        assert_eq!(cleaned("claude 2.1.330").as_deref(), Some("claude 2.1.330"));
        assert_eq!(cleaned("2.1.330.4.5").as_deref(), Some("2.1.330.4.5"));
        assert_eq!(cleaned("12").as_deref(), Some("12"));
    }

    #[test]
    fn control_characters_are_removed_and_whitespace_trimmed() {
        // a title set from a multi-line string keeps its word boundaries
        assert_eq!(
            cleaned("  Fix\tflaky\r\ntests \u{7} ").as_deref(),
            Some("Fix flaky tests")
        );
        assert_eq!(sanitize_title_text("Fix\n\n  bug\t\t now"), "Fix bug now");
        assert_eq!(sanitize_title_text("\n\t Fix"), "Fix");
        assert_eq!(cleaned("\u{1b}]0;Fix\u{7}").as_deref(), Some("]0;Fix"));
        assert_eq!(
            cleaned("  Fix flaky tests  ").as_deref(),
            Some("Fix flaky tests")
        );
    }

    #[test]
    fn invisible_characters_are_dropped() {
        // a bidi override that would hide or reorder the rest of the title
        assert_eq!(cleaned("Fix\u{202E}bug").as_deref(), Some("Fixbug"));
        assert_eq!(sanitize_title_text("a\u{200B}\u{200D}b\u{FEFF}"), "ab");
        assert_eq!(
            sanitize_title_text("one\u{2028}two\u{2029}three"),
            "onetwothree"
        );
        assert_eq!(sanitize_title_text("\u{2066}x\u{2069}y"), "xy");
        // an NBSP is real text, not a line break
        assert_eq!(sanitize_title_text("a\u{00A0}b"), "a\u{00A0}b");
    }

    #[test]
    fn titles_are_capped_by_characters() {
        let long = "ä".repeat(MAX_TITLE_CHARS + 10);
        let title = cleaned(&long).unwrap();
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(title.len(), MAX_TITLE_CHARS * 2);
        assert_eq!(
            cleaned(&"x".repeat(MAX_TITLE_CHARS))
                .unwrap()
                .chars()
                .count(),
            MAX_TITLE_CHARS
        );
    }

    #[test]
    fn realistic_agent_titles() {
        // only a bare generic name is empty; anything else the agent says is kept
        assert_eq!(
            cleaned("✳ Welcome to Claude Code").as_deref(),
            Some("Welcome to Claude Code")
        );
        assert_eq!(
            cleaned("⠋ Refactor auth middleware").as_deref(),
            Some("Refactor auth middleware")
        );
        assert_eq!(cleaned("◐ codex").as_deref(), None);
        assert_eq!(
            cleaned("Codex · ~/code/api").as_deref(),
            Some("Codex · ~/code/api")
        );
        assert_eq!(cleaned("zsh").as_deref(), Some("zsh"));
    }

    #[test]
    fn cwd_title_is_the_basename() {
        assert_eq!(cwd_title(Path::new("/work/api-server")), "api-server");
        assert_eq!(cwd_title(Path::new("/tmp/")), "tmp");
        assert_eq!(cwd_title(Path::new("/")), "shell");
    }

    #[test]
    fn precedence_is_rename_then_session_then_terminal_then_cwd() {
        let cwd = Path::new("/work/api");
        // 3: terminal title (plain shell: used as is)
        assert_eq!(
            resolve_title(None, None, AgentKind::Shell, "vim main.rs", cwd),
            "vim main.rs"
        );
        // 4: basename when nothing was set (the store's default is already the basename)
        assert_eq!(resolve_title(None, None, AgentKind::Shell, "", cwd), "");
        // 2: the hook session title beats the terminal title
        assert_eq!(
            resolve_title(
                None,
                Some("Refactor auth"),
                AgentKind::Claude,
                "✳ Claude Code",
                cwd
            ),
            "Refactor auth"
        );
        // 1: a rename beats everything
        assert_eq!(
            resolve_title(
                Some("mine"),
                Some("Refactor auth"),
                AgentKind::Claude,
                "⠂ Fix",
                cwd
            ),
            "mine"
        );
        assert_eq!(
            resolve_title(Some("mine"), None, AgentKind::Other, "✻ gemini", cwd),
            "mine"
        );
    }

    #[test]
    fn agent_titles_are_cleaned_and_fall_back_to_the_basename() {
        let cwd = Path::new("/work/api");
        assert_eq!(
            resolve_title(None, None, AgentKind::Claude, "⠂ Fix flaky tests", cwd),
            "Fix flaky tests"
        );
        assert_eq!(
            resolve_title(None, None, AgentKind::Codex, "◐ Codex", cwd),
            "api"
        );
        assert_eq!(resolve_title(None, None, AgentKind::Other, "", cwd), "api");
        // the same title on a plain shell is not cleaned
        assert_eq!(
            resolve_title(None, None, AgentKind::Shell, "◐ Codex", cwd),
            "◐ Codex"
        );
    }

    #[test]
    fn title_status_hint_reads_the_leading_spinner() {
        // braille first character: working
        for raw in [
            "⠋ Fix flaky tests",
            "⠙ Fix flaky tests",
            "⣿ Render docs",
            "⠂ Claude Code",
            "  ⠋ Fix flaky tests",
            "⠁",
        ] {
            assert_eq!(title_status_hint(raw), Some(AgentPhase::Working), "{raw:?}");
        }
        // a leading ✳ or another status glyph: idle
        for raw in [
            "✳ Claude Code",
            "✻ Write tests",
            "✳ 2.1.330",
            "⏺ Codex",
            "● Review",
        ] {
            assert_eq!(title_status_hint(raw), Some(AgentPhase::Idle), "{raw:?}");
        }
        // no status glyph: no information (a spinner later in the title is text)
        for raw in [
            "Claude Code",
            "Fix flaky tests",
            "2.1.330",
            "",
            "   ",
            "Fix ⠋ flaky tests",
        ] {
            assert_eq!(title_status_hint(raw), None, "{raw:?}");
        }
    }

    /// `shown_phase` with a title literal.
    fn phase(
        hook_session: bool,
        hook_phase: AgentPhase,
        enabled: bool,
        detected: AgentKind,
        title: &str,
    ) -> AgentPhase {
        shown_phase(hook_session, hook_phase, enabled, detected, || {
            title.to_string()
        })
    }

    #[test]
    fn hook_data_wins_over_the_title_hint() {
        for enabled in [false, true] {
            for hook_phase in [AgentPhase::Idle, AgentPhase::Working, AgentPhase::Done] {
                assert_eq!(
                    phase(true, hook_phase, enabled, AgentKind::Codex, "✳ idle"),
                    hook_phase,
                    "enabled={enabled}"
                );
            }
        }
        // without a hook session the stored hook phase is never shown
        assert_eq!(
            phase(false, AgentPhase::Working, true, AgentKind::Claude, "✳ x"),
            AgentPhase::Idle
        );
    }

    #[test]
    fn the_hint_needs_the_setting_and_a_detected_agent() {
        let spinning = "⠋ Fix flaky tests";
        // the setting gates the hint, and only for a detected agent
        assert_eq!(
            phase(false, AgentPhase::Idle, true, AgentKind::Claude, spinning),
            AgentPhase::Working
        );
        assert_eq!(
            phase(
                false,
                AgentPhase::Idle,
                true,
                AgentKind::Other,
                "✳ Claude Code"
            ),
            AgentPhase::Idle
        );
        // a title without a glyph counts as idle
        assert_eq!(
            phase(
                false,
                AgentPhase::Idle,
                true,
                AgentKind::Claude,
                "Fix flaky tests"
            ),
            AgentPhase::Idle
        );
        // setting off, or no agent detected: idle whatever the title says
        assert_eq!(
            phase(false, AgentPhase::Idle, false, AgentKind::Claude, spinning),
            AgentPhase::Idle
        );
        assert_eq!(
            phase(false, AgentPhase::Idle, true, AgentKind::Shell, spinning),
            AgentPhase::Idle
        );
    }

    #[test]
    fn the_title_is_read_only_when_the_hint_applies() {
        let reads = std::cell::Cell::new(0);
        let counting = || {
            reads.set(reads.get() + 1);
            "⠋ Fix flaky tests".to_string()
        };
        shown_phase(true, AgentPhase::Done, true, AgentKind::Claude, counting);
        shown_phase(false, AgentPhase::Idle, false, AgentKind::Claude, counting);
        shown_phase(false, AgentPhase::Idle, true, AgentKind::Shell, counting);
        assert_eq!(reads.get(), 0);
        assert_eq!(
            shown_phase(false, AgentPhase::Idle, true, AgentKind::Claude, counting),
            AgentPhase::Working
        );
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn hook_kind_wins_while_a_session_is_active() {
        assert_eq!(
            merge_kind(AgentKind::Claude, AgentKind::Other),
            AgentKind::Claude
        );
        assert_eq!(
            merge_kind(AgentKind::Codex, AgentKind::Shell),
            AgentKind::Codex
        );
        assert_eq!(
            merge_kind(AgentKind::Shell, AgentKind::Codex),
            AgentKind::Codex
        );
        assert_eq!(
            merge_kind(AgentKind::Shell, AgentKind::Other),
            AgentKind::Other
        );
        assert_eq!(
            merge_kind(AgentKind::Shell, AgentKind::Shell),
            AgentKind::Shell
        );
    }
}
