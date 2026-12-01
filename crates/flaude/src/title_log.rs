//! Calibration aid for `sidebar.title_status` (SPEC §3.13.2). With `FLAUDE_LOG_TITLES=<file>`
//! set, every raw terminal-title change is appended to that file as one line
//! `timestamp<TAB>tab_id<TAB>escaped title`, in debug and release builds alike, so a real
//! agent session can be captured and the working/idle rule checked against facts. Nothing
//! else is logged, and nothing at all unless the variable is set. Main-thread only.

use crate::tabs::TabId;
use std::cell::RefCell;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The environment variable that turns the title log on.
pub const ENV: &str = "FLAUDE_LOG_TITLES";
/// The environment variable that turns the agent-event log on: one line per hook event with
/// its typed fields only (event, sub-agent id and type, tool name, background task types),
/// never free text. For finding out what an agent really sends when a tab shows nothing.
pub const EVENTS_ENV: &str = "FLAUDE_LOG_EVENTS";

/// The log file, opened on first use (`None` when the variable is unset or unusable).
#[derive(Default)]
struct LogFile {
    opened: bool,
    file: Option<File>,
}

thread_local! {
    static LOG: RefCell<LogFile> = RefCell::new(LogFile::default());
    static EVENTS: RefCell<LogFile> = RefCell::new(LogFile::default());
}

/// One log line: seconds since the epoch with millisecond precision, the tab, the title.
pub fn line(timestamp: f64, tab_id: &TabId, raw: &str) -> String {
    format!("{timestamp:.3}\t{tab_id}\t{}", escaped(raw))
}

/// `raw` on one line: control characters become `\t`, `\n`, `\r` or `\u{..}`, a backslash
/// is doubled; everything else (braille spinners included) stays as it is so the log reads
/// like the title.
fn escaped(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out
}

/// Record a raw title change; a no-op unless `FLAUDE_LOG_TITLES` names a writable file.
pub fn log(tab_id: &TabId, raw: &str) {
    LOG.with(|cell| {
        let mut state = cell.borrow_mut();
        if !state.opened {
            state.opened = true;
            state.file = open();
        }
        let Some(file) = state.file.as_mut() else {
            return;
        };
        let _ = writeln!(file, "{}", line(now(), tab_id, raw));
    });
}

/// One agent event as a log line: the typed fields only. Background tasks are listed by their
/// type (`subagent`, `shell`), as the reducer sees them.
pub fn event_line(timestamp: f64, event: &flaude_proto::AgentEvent) -> String {
    let background: Vec<&str> = event
        .background
        .iter()
        .map(|task| task.kind.as_str())
        .collect();
    format!(
        "{timestamp:.3}\t{}\t{}\tagent_id={}\tagent_type={}\ttool={}\tbackground=[{}]",
        event.tab_id,
        event.event,
        event.agent_id.as_deref().unwrap_or("-"),
        event.agent_type.as_deref().unwrap_or("-"),
        event.tool_name.as_deref().unwrap_or("-"),
        background.join(",")
    )
}

/// Record one agent event; a no-op unless `FLAUDE_LOG_EVENTS` names a writable file.
pub fn log_event(event: &flaude_proto::AgentEvent) {
    EVENTS.with(|cell| {
        let mut state = cell.borrow_mut();
        if !state.opened {
            state.opened = true;
            state.file = open_from(std::env::var_os(EVENTS_ENV).as_deref());
        }
        let Some(file) = state.file.as_mut() else {
            return;
        };
        let _ = writeln!(file, "{}", event_line(now(), event));
    });
}

/// Open (creating if needed) the file `FLAUDE_LOG_TITLES` names, for appending.
fn open() -> Option<File> {
    open_from(std::env::var_os(ENV).as_deref())
}

/// `path` for appending, created if missing; unset or empty means no log, and a file that
/// cannot be opened means no log either (one warning, nothing is shown in the UI).
fn open_from(path: Option<&std::ffi::OsStr>) -> Option<File> {
    let path = path.filter(|path| !path.is_empty())?;
    // Owner-only (titles can carry project names), and never through a symlink: a link at
    // the path would send the log to whatever it points at.
    let opened = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path);
    match opened {
        Ok(file) => Some(file),
        Err(error) => {
            tracing::warn!("{ENV}: cannot write {}: {error}", Path::new(path).display());
            None
        }
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_timestamp_tab_and_escaped_title() {
        let id = TabId(uuid::Uuid::nil());
        let text = line(1_737_686_400.123_6, &id, "⠂ Fix\tflaky\n\u{1b}]0;x\u{7}\\");
        assert_eq!(
            text,
            "1737686400.124\t00000000-0000-0000-0000-000000000000\t⠂ Fix\\tflaky\\n\\u{1b}]0;x\\u{7}\\\\"
        );
        // no raw tab or newline ever reaches the file: one line per change
        let text = line(0.0, &id, "plain");
        assert!(!text.contains('\n') && text.matches('\t').count() == 2);
        assert!(text.starts_with("0.000\t"));
    }

    #[test]
    fn the_log_is_off_unless_the_variable_names_a_writable_file() {
        assert!(open_from(None).is_none());
        assert!(open_from(Some("".as_ref())).is_none());
        let dir = tempfile::tempdir().unwrap();
        // a directory cannot be appended to: no log, no panic
        assert!(open_from(Some(dir.path().as_os_str())).is_none());
        let file = dir.path().join("titles.log");
        let mut log = open_from(Some(file.as_os_str())).unwrap();
        assert!(file.exists());
        writeln!(log, "{}", line(1.5, &TabId(uuid::Uuid::nil()), "⠋ Fix")).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "1.500\t00000000-0000-0000-0000-000000000000\t⠋ Fix\n"
        );
    }

    #[test]
    fn an_event_line_carries_typed_fields_only() {
        let event = flaude_proto::AgentEvent {
            tab_id: "t1".into(),
            agent: "claude".into(),
            event: "SubagentStop".into(),
            session_id: Some("s".into()),
            session_title: Some("private title".into()),
            tool_name: None,
            notification_type: None,
            agent_id: Some("agent-1".into()),
            agent_type: Some("Explore".into()),
            background: vec![flaude_proto::BackgroundTask {
                kind: "subagent".into(),
                agent_type: Some("Explore".into()),
            }],
            crons: None,
            is_interrupt: None,
            source: None,
            // A raw payload would be a privacy leak: the line must never include it.
            transcript_path: None,
            agent_transcript_path: None,
            payload: serde_json::json!({"prompt": "secret prompt text"}),
        };
        let line = event_line(1.5, &event);
        assert_eq!(
            line,
            "1.500\tt1\tSubagentStop\tagent_id=agent-1\tagent_type=Explore\ttool=-\tbackground=[subagent]"
        );
        assert!(
            !line.contains("private"),
            "the session title never reaches the log"
        );
    }

    #[test]
    fn a_new_log_is_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("titles.log");
        let _log = open_from(Some(file.as_os_str())).unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "titles can name private projects");
    }

    #[test]
    fn a_symlink_at_the_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere.txt");
        std::fs::write(&target, "keep").unwrap();
        let link = dir.path().join("titles.log");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(open_from(Some(link.as_os_str())).is_none());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    }
}
