//! `flaude-ctl hook <agent> <event>`: forward an agent hook event to the app. Never fails, never prints
//! to stdout (hook stdout can be interpreted by the agent).
//!
//! Only the typed fields the app shows (SPEC §3.8.5, §3.9.2, §3.12.1) are extracted from the
//! hook JSON and forwarded; the raw payload is never sent, and the app never sees it. From a
//! `Stop` / `SubagentStop` input only the background task types and the cron count travel:
//! `description`, `command`, `prompt` and `last_assistant_message` are never read.

use flaude_proto::{AgentEvent, BackgroundTask, Client, Request};
use serde_json::Value;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Default budget for one hook invocation (connect, request, response). A hook must never
/// slow the agent down, so production always uses this value.
pub const BUDGET: Duration = Duration::from_millis(300);
/// Environment variable that overrides [`BUDGET`] (milliseconds). Read only by
/// `flaude-ctl hook`; it exists so a test that runs on a loaded machine can give the hook
/// more time without weakening the production default.
const BUDGET_ENV: &str = "FLAUDE_HOOK_BUDGET_MS";
/// Most the override may raise the budget to, so a bad value can neither hang a hook nor
/// overflow the deadline arithmetic.
const MAX_BUDGET_MS: u64 = 60_000;
/// Max stdin bytes read; larger payloads are replaced by a marker.
pub const MAX_STDIN: usize = 512 * 1024;
/// Max stored characters for a session title (SPEC §3.8.1).
pub const MAX_TITLE_CHARS: usize = 120;
/// Max stored characters for a tool, notification type or sub-agent type name.
pub const MAX_NAME_CHARS: usize = 40;
/// Max stored characters for a sub-agent id (SPEC §3.9.2).
pub const MAX_AGENT_ID_CHARS: usize = 64;
/// Most background tasks reported per `Stop` / `SubagentStop` (SPEC §3.12.1).
pub const MAX_BACKGROUND_TASKS: usize = 8;

pub(crate) fn debug(msg: impl std::fmt::Display) {
    if std::env::var("FLAUDE_DEBUG").as_deref() == Ok("1") {
        eprintln!("flaude-ctl: {msg}");
    }
}

/// The hook JSON fields Flaude needs, already sanitized.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HookFields {
    pub session_id: Option<String>,
    pub session_title: Option<String>,
    pub tool_name: Option<String>,
    pub notification_type: Option<String>,
    /// `agent_id` of the sub-agent the hook fired in; absent for the parent agent.
    pub agent_id: Option<String>,
    /// `agent_type` of that sub-agent (e.g. `Explore`).
    pub agent_type: Option<String>,
    /// Types of the background tasks a `Stop` / `SubagentStop` reports (SPEC §3.12.1).
    pub background: Vec<BackgroundTask>,
    /// Number of scheduled session crons in that event; `None` when it carried no list.
    pub crons: Option<u32>,
    /// `is_interrupt` of `PostToolUseFailure` (SPEC §3.12.4).
    pub is_interrupt: Option<bool>,
    /// `source` of a `SessionStart` hook (`startup`, `resume`, `clear`, `compact`).
    pub source: Option<String>,
    /// `transcript_path`: where Claude Code writes this session's transcript (a path only,
    /// never its content); lets the sub-agent viewer find the agent's own file (SPEC §3.18).
    pub transcript_path: Option<String>,
    /// `agent_transcript_path` of a `SubagentStop`: the sub-agent's own transcript file.
    pub agent_transcript_path: Option<String>,
}

/// The longest file path kept, in characters.
const MAX_PATH_CHARS: usize = 1024;

/// An absolute file path from the hook JSON: sanitized like any text field, and only kept when
/// it starts with `/` (a relative or empty value names nothing the viewer could open).
fn path_field(value: &Value, key: &str) -> Option<String> {
    field(value, key, MAX_PATH_CHARS).filter(|path| path.starts_with('/'))
}

/// Strip control characters (newlines included), trim, and cap the length.
/// `None` when there is nothing left to show.
pub fn sanitize(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let value = raw?;
    let cleaned: String = value.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(max_chars).collect())
}

/// Read the string field `key` out of the hook JSON, sanitized and length-capped.
fn field(value: &Value, key: &str, max_chars: usize) -> Option<String> {
    let raw = value.get(key).and_then(Value::as_str);
    sanitize(raw, max_chars)
}

/// Parse hook stdin into the typed fields (SPEC §3.8.5); tolerant of empty/invalid JSON.
pub fn parse_fields(raw: &[u8], truncated: bool) -> HookFields {
    if truncated {
        return HookFields::default();
    }
    let Ok(value) = serde_json::from_slice::<Value>(raw) else {
        return HookFields::default();
    };
    HookFields {
        session_id: value
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        session_title: field(&value, "session_title", MAX_TITLE_CHARS),
        tool_name: field(&value, "tool_name", MAX_NAME_CHARS),
        notification_type: field(&value, "notification_type", MAX_NAME_CHARS),
        agent_id: field(&value, "agent_id", MAX_AGENT_ID_CHARS),
        agent_type: field(&value, "agent_type", MAX_NAME_CHARS),
        background: background_tasks(&value),
        crons: value
            .get("session_crons")
            .and_then(Value::as_array)
            .map(|crons| crons.len() as u32),
        is_interrupt: value.get("is_interrupt").and_then(Value::as_bool),
        source: field(&value, "source", MAX_NAME_CHARS),
        transcript_path: path_field(&value, "transcript_path"),
        agent_transcript_path: path_field(&value, "agent_transcript_path"),
    }
}

/// `background_tasks[].type` and `agent_type` (SPEC §3.12.1), at most [`MAX_BACKGROUND_TASKS`],
/// sanitized. Entries without a usable type are skipped; the other fields of an entry are
/// never looked at.
fn background_tasks(value: &Value) -> Vec<BackgroundTask> {
    let Some(Value::Array(tasks)) = value.get("background_tasks") else {
        return Vec::new();
    };
    tasks
        .iter()
        .filter_map(|task| {
            let kind = field(task, "type", MAX_NAME_CHARS)?;
            Some(BackgroundTask {
                kind,
                agent_type: field(task, "agent_type", MAX_NAME_CHARS),
            })
        })
        .take(MAX_BACKGROUND_TASKS)
        .collect()
}

/// Stdin read on a helper thread until EOF, whatever its size or pace. The caller takes at
/// most `max` bytes within a budget for its own parsing ([`StdinStream::take`]) and may
/// stream everything, from the first byte on, to a wrapped command ([`StdinStream::feed`]),
/// which then sees exactly the stdin it would have had without the bridge. A terminal on
/// fd 0 yields nothing. Dropping the stream without feeding it stops the reader at the next
/// chunk.
pub(crate) struct StdinStream {
    /// Everything read so far, in order (it may run past `max` by one chunk).
    prefix: Vec<u8>,
    /// Chunks read but not yet taken; closes when stdin does or the reader fails.
    chunks: mpsc::Receiver<Vec<u8>>,
}

/// How much the reader hands over at a time.
const CHUNK: usize = 64 * 1024;

impl StdinStream {
    /// Start reading fd 0 on a helper thread.
    pub(crate) fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        // SAFETY: isatty on fd 0 is always safe to call.
        if unsafe { libc::isatty(0) } != 1 {
            std::thread::spawn(move || read_chunks(tx));
        }
        Self {
            prefix: Vec::new(),
            chunks: rx,
        }
    }

    /// Take at most `max` bytes, waiting for them no longer than `deadline`. Returns the
    /// bytes and whether stdin had more than that (so the bytes are cut off).
    pub(crate) fn take(&mut self, deadline: Instant, max: usize) -> (Vec<u8>, bool) {
        while self.prefix.len() <= max {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(chunk) = self.chunks.recv_timeout(remaining) else {
                break;
            };
            self.prefix.extend_from_slice(&chunk);
        }
        let end = self.prefix.len().min(max);
        (self.prefix[..end].to_vec(), self.prefix.len() > max)
    }

    /// Copy all of stdin, in order, to `writer` on a helper thread: what was taken and the
    /// rest as it arrives, until stdin closes or the write fails. Returns the thread.
    pub(crate) fn feed(self, writer: impl Write + Send + 'static) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || forward(writer, self.prefix, self.chunks))
    }
}

/// Write `prefix`, then every chunk as it arrives, to `writer`; stop at the end of stdin or
/// on the first failed write (the command closed its stdin).
fn forward(mut writer: impl Write, prefix: Vec<u8>, chunks: mpsc::Receiver<Vec<u8>>) {
    if writer.write_all(&prefix).is_err() {
        return;
    }
    while let Ok(chunk) = chunks.recv() {
        if writer.write_all(&chunk).is_err() {
            return;
        }
    }
}

/// Read fd 0 chunk by chunk until it closes, handing each chunk to `tx`; stop when the
/// receiver is gone.
fn read_chunks(tx: mpsc::Sender<Vec<u8>>) {
    let mut stdin = std::io::stdin().lock();
    let mut buf = [0u8; CHUNK];
    loop {
        let read = stdin.read(&mut buf);
        match read {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if tx.send(buf[..n].to_vec()).is_err() {
                    return;
                }
            }
        }
    }
}

/// Read stdin up to `max` bytes, giving up at `deadline`. Returns the bytes and whether
/// they were cut off.
pub(crate) fn read_stdin_bounded(deadline: Instant, max: usize) -> (Vec<u8>, bool) {
    StdinStream::start().take(deadline, max)
}

/// One hook invocation: where to send it and what to send.
pub struct HookCall<'a> {
    pub socket: &'a Path,
    pub tab_id: &'a str,
    pub agent: &'a str,
    pub event: &'a str,
    /// Raw stdin bytes (possibly empty or invalid JSON).
    pub raw_payload: &'a [u8],
    /// Stdin exceeded [`MAX_STDIN`] and was cut off.
    pub truncated: bool,
    pub deadline: Instant,
}

/// The `agent.event` a hook call sends: its typed fields only, never the raw payload.
pub fn event_for(call: &HookCall) -> AgentEvent {
    let fields = parse_fields(call.raw_payload, call.truncated);
    AgentEvent {
        tab_id: call.tab_id.to_owned(),
        agent: call.agent.to_owned(),
        event: call.event.to_owned(),
        session_id: fields.session_id,
        session_title: fields.session_title,
        tool_name: fields.tool_name,
        notification_type: fields.notification_type,
        agent_id: fields.agent_id,
        agent_type: fields.agent_type,
        background: fields.background,
        crons: fields.crons,
        is_interrupt: fields.is_interrupt,
        source: fields.source,
        transcript_path: fields.transcript_path,
        agent_transcript_path: fields.agent_transcript_path,
        payload: Value::Null,
    }
}

/// Core logic with explicit inputs (testable). The error is only used for debug logging.
pub fn send(call: &HookCall) -> Result<(), String> {
    let remaining = call.deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err("budget exhausted".into());
    }
    let mut client = Client::connect(call.socket, remaining).map_err(|e| e.to_string())?;
    let request = Request::AgentEvent(Box::new(event_for(call)));
    let response = client.call(request).map_err(|e| e.to_string())?;
    response
        .into_result()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The budget for this invocation: [`BUDGET`], or `FLAUDE_HOOK_BUDGET_MS` when it names a
/// positive number of milliseconds (capped at [`MAX_BUDGET_MS`]).
fn budget() -> Duration {
    let override_ms = std::env::var(BUDGET_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok());
    budget_from(override_ms)
}

/// [`budget`] without the environment read, so the rule is testable: zero and absent mean
/// the default, everything above [`MAX_BUDGET_MS`] is capped.
fn budget_from(override_ms: Option<u64>) -> Duration {
    match override_ms.filter(|ms| *ms > 0) {
        Some(ms) => Duration::from_millis(ms.min(MAX_BUDGET_MS)),
        None => BUDGET,
    }
}

/// Agents whose hook installer is gone but whose entries may still sit in a user's config
/// from an earlier Flaude version. The Codex installer was removed on 2026-11-26 (owner
/// decision, SPEC §1.2.7); the hook command stays accepted and does nothing, so an old
/// `~/.codex/hooks.json` entry never slows or breaks a Codex session.
const LEGACY_AGENTS: &[&str] = &["codex"];

/// True for an agent Flaude no longer adapts: `hook <agent> <event>` exits 0 at once.
pub fn is_legacy_agent(agent: &str) -> bool {
    LEGACY_AGENTS.contains(&agent)
}

/// Entry point; always returns normally so the caller exits 0.
pub fn run(agent: &str, event: &str) {
    if is_legacy_agent(agent) {
        return;
    }
    let start = Instant::now();
    let deadline = start + budget();
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let (Some(socket), Some(tab_id)) = (env("FLAUDE_SOCKET"), env("FLAUDE_TAB_ID")) else {
        return;
    };
    let (raw, truncated) = read_stdin_bounded(deadline, MAX_STDIN);
    let call = HookCall {
        socket: Path::new(&socket),
        tab_id: &tab_id,
        agent,
        event,
        raw_payload: &raw,
        truncated,
        deadline,
    };
    if let Err(error) = send(&call) {
        debug(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_controls_and_caps() {
        assert_eq!(
            sanitize(Some("Refactor\n auth\tmiddleware"), MAX_TITLE_CHARS).as_deref(),
            Some("Refactor authmiddleware")
        );
        assert_eq!(sanitize(Some("  trim  "), 40).as_deref(), Some("trim"));
        assert_eq!(sanitize(Some(""), 40), None);
        assert_eq!(sanitize(Some("\n\u{0}"), 40), None);
        assert_eq!(sanitize(None, 40), None);
        let long = "x".repeat(MAX_TITLE_CHARS + 10);
        assert_eq!(
            sanitize(Some(&long), MAX_TITLE_CHARS).map(|s| s.chars().count()),
            Some(MAX_TITLE_CHARS)
        );
        // the cap counts characters, not bytes
        assert_eq!(
            sanitize(Some(&"ä".repeat(MAX_NAME_CHARS + 5)), MAX_NAME_CHARS)
                .map(|s| (s.chars().count(), s.len())),
            Some((MAX_NAME_CHARS, MAX_NAME_CHARS * 2))
        );
    }

    #[test]
    fn a_legacy_codex_hook_is_a_no_op() {
        // An already-installed Codex config still calls this; it must do nothing, fast.
        assert!(is_legacy_agent("codex"));
        assert!(!is_legacy_agent("claude"));
        assert!(!is_legacy_agent("gemini"));
    }

    #[test]
    fn the_budget_override_is_capped() {
        assert_eq!(budget_from(None), BUDGET);
        assert_eq!(budget_from(Some(0)), BUDGET);
        assert_eq!(budget_from(Some(5_000)), Duration::from_millis(5_000));
        assert_eq!(
            budget_from(Some(u64::MAX)),
            Duration::from_millis(MAX_BUDGET_MS)
        );
    }

    #[test]
    fn fields_from_a_realistic_claude_hook() {
        let raw = br#"{"session_id":"s1","transcript_path":"/tmp/t.jsonl","cwd":"/repo","hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{"file_path":"/secret/x.rs","old_string":"a"}}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.session_id.as_deref(), Some("s1"));
        assert_eq!(fields.tool_name.as_deref(), Some("Edit"));
        assert_eq!(fields.session_title, None);
        assert_eq!(fields.notification_type, None);
        assert_eq!(fields.agent_id, None);
        assert_eq!(fields.agent_type, None);
    }

    #[test]
    fn subagent_fields_are_extracted_sanitized_and_capped() {
        // Shape from https://code.claude.com/docs/en/hooks#subagentstart (Codex sends the same).
        let raw = br#"{"session_id":"abc123","hook_event_name":"SubagentStart","agent_id":"agent-abc123","agent_type":"Explore","transcript_path":"/Users/x/.claude/projects/abc123.jsonl"}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.agent_id.as_deref(), Some("agent-abc123"));
        assert_eq!(fields.agent_type.as_deref(), Some("Explore"));
        // a tool hook fired inside the sub-agent identifies it too
        let raw = br#"{"hook_event_name":"PreToolUse","agent_id":"agent-abc123","agent_type":"Explore","tool_name":"Grep","tool_input":{"pattern":"secret"}}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.agent_id.as_deref(), Some("agent-abc123"));
        assert_eq!(fields.tool_name.as_deref(), Some("Grep"));
        // control characters are stripped, overlong values capped by characters
        let raw = br#"{"agent_id":"a\nb\u0001","agent_type":"Explore\u0007"}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.agent_id.as_deref(), Some("ab"));
        assert_eq!(fields.agent_type.as_deref(), Some("Explore"));
        let long_id = "i".repeat(MAX_AGENT_ID_CHARS + 5);
        let long_type = "T".repeat(MAX_NAME_CHARS + 5);
        let raw = format!(r#"{{"agent_id":"{long_id}","agent_type":"{long_type}"}}"#);
        let fields = parse_fields(raw.as_bytes(), false);
        assert_eq!(
            fields.agent_id.map(|v| v.chars().count()),
            Some(MAX_AGENT_ID_CHARS)
        );
        assert_eq!(
            fields.agent_type.map(|v| v.chars().count()),
            Some(MAX_NAME_CHARS)
        );
        // Claude reports an empty agent_type for its internal agents: nothing to show
        let fields = parse_fields(br#"{"agent_id":"a1","agent_type":""}"#, false);
        assert_eq!(fields.agent_id.as_deref(), Some("a1"));
        assert_eq!(fields.agent_type, None);
    }

    #[test]
    fn fields_missing_or_wrong_types_are_none() {
        assert_eq!(parse_fields(b"{}", false), HookFields::default());
        assert_eq!(parse_fields(b"", false), HookFields::default());
        assert_eq!(parse_fields(b"{oops", false), HookFields::default());
        assert_eq!(parse_fields(b"{", true), HookFields::default());
        // non-string values are ignored
        let raw = br#"{"session_id":5,"tool_name":["Bash"],"session_title":null}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields, HookFields::default());
    }

    #[test]
    fn session_start_title_is_extracted_and_sanitized() {
        let raw = br#"{"session_id":"s1","hook_event_name":"SessionStart","session_title":"Refactor\n auth & <secrets>"}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(
            fields.session_title.as_deref(),
            Some("Refactor auth & <secrets>")
        );
        let long_title = "T".repeat(MAX_TITLE_CHARS + 5);
        let raw = format!(r#"{{"session_title":"{long_title}"}}"#);
        let fields = parse_fields(raw.as_bytes(), false);
        assert_eq!(
            fields.session_title.map(|t| t.chars().count()),
            Some(MAX_TITLE_CHARS)
        );
    }

    #[test]
    fn session_start_source_is_extracted_and_sanitized() {
        let fields = parse_fields(
            br#"{"hook_event_name":"SessionStart","source":"compact"}"#,
            false,
        );
        assert_eq!(fields.source.as_deref(), Some("compact"));
        // sanitized like every other name field; absent when missing or not a string
        let fields = parse_fields(br#"{"source":"re\nsume"}"#, false);
        assert_eq!(fields.source.as_deref(), Some("resume"));
        assert_eq!(
            parse_fields(br#"{"hook_event_name":"Stop"}"#, false).source,
            None
        );
        assert_eq!(parse_fields(br#"{"source":7}"#, false).source, None);
    }

    #[test]
    fn notification_type_is_extracted() {
        let raw = br#"{"session_id":"s1","hook_event_name":"Notification","notification_type":"idle_prompt","message":"Claude is waiting"}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.notification_type.as_deref(), Some("idle_prompt"));
    }

    /// A `HookCall` over `raw` for the tests (no socket is touched by `event_for`).
    fn call_over<'a>(event: &'a str, raw: &'a [u8]) -> HookCall<'a> {
        HookCall {
            socket: Path::new("/nonexistent"),
            tab_id: "tab-1",
            agent: "claude",
            event,
            raw_payload: raw,
            truncated: false,
            deadline: Instant::now(),
        }
    }

    #[test]
    fn stop_background_fields_come_from_the_docs_example() {
        // Shape from https://code.claude.com/docs/en/hooks#stop-input (one shell task, one cron)
        let raw = br#"{"session_id":"abc123","transcript_path":"~/.claude/projects/.../00893aaf.jsonl","cwd":"/Users/...","permission_mode":"default","hook_event_name":"Stop","stop_hook_active":true,"last_assistant_message":"I've completed the refactoring. Here's a summary...","background_tasks":[{"id":"task-001","type":"shell","status":"running","description":"tail logs","command":"tail -f /var/log/syslog"}],"session_crons":[{"id":"cron-001","schedule":"0 9 * * 1-5","recurring":true,"prompt":"check the build"}]}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(
            fields.background,
            vec![BackgroundTask {
                kind: "shell".into(),
                agent_type: None
            }]
        );
        assert_eq!(fields.crons, Some(1));
        assert_eq!(fields.session_id.as_deref(), Some("abc123"));
    }

    #[test]
    fn free_text_fields_never_reach_the_app() {
        // The same Stop input with a sub-agent task: everything free-text stays out of the
        // request, including the serialized line the socket would carry (SPEC §3.12.1).
        let raw = br#"{"session_id":"abc123","hook_event_name":"Stop","last_assistant_message":"SECRET-SUMMARY","background_tasks":[{"id":"task-002","type":"subagent","status":"running","description":"SECRET-DESCRIPTION","agent_type":"Explore"},{"id":"task-001","type":"shell","description":"SECRET-DESC2","command":"SECRET-COMAND tail -f /var/log/syslog"}],"session_crons":[{"id":"cron-001","prompt":"SECRET-PROMPT"}]}"#;
        let event = event_for(&call_over("Stop", raw));
        let line = serde_json::to_string(&Request::AgentEvent(Box::new(event))).unwrap();
        for secret in [
            "SECRET-SUMMARY",
            "SECRET-DESCRIPTION",
            "SECRET-DESC2",
            "SECRET-COMAND",
            "SECRET-PROMPT",
            "tail logs",
            "/var/log/syslog",
            "check the build",
        ] {
            assert!(!line.contains(secret), "{secret} leaked: {line}");
        }
        assert!(line.contains(
            r#""background":[{"type":"subagent","agent_type":"Explore"},{"type":"shell"}]"#
        ));
        assert!(line.contains(r#""crons":1"#));
        assert!(!line.contains("payload"));
    }

    #[test]
    fn background_entries_are_capped_and_sanitized() {
        let tasks: Vec<String> = (0..12)
            .map(|n| format!(r#"{{"type":"t{n}\n","agent_type":"A\u0001{n}"}}"#))
            .collect();
        let raw = format!(r#"{{"background_tasks":[{}]}}"#, tasks.join(","));
        let fields = parse_fields(raw.as_bytes(), false);
        assert_eq!(fields.background.len(), MAX_BACKGROUND_TASKS);
        assert_eq!(fields.background[0].kind, "t0");
        assert_eq!(fields.background[0].agent_type.as_deref(), Some("A0"));
        let long = "T".repeat(MAX_NAME_CHARS + 5);
        let raw = format!(r#"{{"background_tasks":[{{"type":"{long}"}}]}}"#);
        assert_eq!(
            parse_fields(raw.as_bytes(), false).background[0]
                .kind
                .chars()
                .count(),
            MAX_NAME_CHARS
        );
    }

    #[test]
    fn background_entries_need_a_type_and_a_real_list() {
        // entries without a usable type are skipped, non-objects ignored
        let raw = br#"{"background_tasks":[{"description":"no type"},{"type":"  "},{"type":"shell"},7,"x"]}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.background.len(), 1);
        assert_eq!(fields.background[0].kind, "shell");
        // no list, a null list or a non-array: nothing in flight and no cron count
        let shapes: [&[u8]; 3] = [
            b"{}",
            br#"{"background_tasks":null,"session_crons":null}"#,
            br#"{"background_tasks":{"type":"shell"},"session_crons":3}"#,
        ];
        for raw in shapes {
            let fields = parse_fields(raw, false);
            assert!(fields.background.is_empty(), "{raw:?}");
            assert_eq!(fields.crons, None, "{raw:?}");
        }
        assert_eq!(
            parse_fields(br#"{"session_crons":[]}"#, false).crons,
            Some(0)
        );
        // a cut-off payload yields nothing at all
        let fields = parse_fields(br#"{"background_tasks":[{"type":"shell"}]}"#, true);
        assert!(fields.background.is_empty());
        assert_eq!(fields.crons, None);
    }

    #[test]
    fn is_interrupt_is_extracted_as_a_bool() {
        // Shape from https://code.claude.com/docs/en/hooks#posttoolusefailure-input
        let raw = br#"{"session_id":"abc123","hook_event_name":"PostToolUseFailure","tool_name":"Bash","tool_input":{"command":"npm test"},"error":"Exit code 1","is_interrupt":true,"duration_ms":4187}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.is_interrupt, Some(true));
        assert_eq!(fields.tool_name.as_deref(), Some("Bash"));
        // the tool input and the error text are never read
        let line = serde_json::to_string(&Request::AgentEvent(Box::new(event_for(&call_over(
            "PostToolUseFailure",
            raw,
        )))))
        .unwrap();
        assert!(!line.contains("npm test") && !line.contains("Exit code 1"));
        assert_eq!(
            parse_fields(br#"{"is_interrupt":"true"}"#, false).is_interrupt,
            None
        );
        assert_eq!(
            parse_fields(br#"{"is_interrupt":false}"#, false).is_interrupt,
            Some(false)
        );
    }

    /// The sub-agent viewer needs two paths and nothing else from the transcript: they are kept
    /// only when absolute, with control characters stripped (SPEC §3.18).
    #[test]
    fn transcript_paths_are_absolute_paths_only() {
        let raw = br#"{"transcript_path":"/Users/x/.claude/projects/p/s1.jsonl",
            "agent_transcript_path":"/Users/x/.claude/projects/p/s1/subagents/agent-a1.jsonl\n"}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(
            fields.transcript_path.as_deref(),
            Some("/Users/x/.claude/projects/p/s1.jsonl")
        );
        assert_eq!(
            fields.agent_transcript_path.as_deref(),
            Some("/Users/x/.claude/projects/p/s1/subagents/agent-a1.jsonl")
        );
        let relative = parse_fields(br#"{"transcript_path":"relative/s1.jsonl"}"#, false);
        assert_eq!(
            relative.transcript_path, None,
            "a relative path names nothing"
        );
        let missing = parse_fields(br#"{"session_id":"s"}"#, false);
        assert_eq!(missing.transcript_path, None);
    }
}
