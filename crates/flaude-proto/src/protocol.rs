//! Wire protocol: one JSON object per line.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead};

pub const PROTOCOL_VERSION: u32 = 1;
/// Maximum size of a single protocol line (including the newline).
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("message exceeds {MAX_LINE_BYTES} bytes")]
    LineTooLong,
    #[error("invalid json: {0}")]
    InvalidJson(String),
    #[error("unsupported protocol version {0}")]
    BadVersion(u64),
    #[error("unknown method: {0}")]
    UnknownMethod(String),
    #[error("invalid params: {0}")]
    InvalidParams(String),
    #[error("connection closed")]
    Closed,
    #[error("timed out")]
    Timeout,
    #[error("remote error {}: {}", .0.code, .0.message)]
    Remote(ErrorBody),
}

impl ProtoError {
    /// Stable machine-readable code for error responses.
    pub fn code(&self) -> &'static str {
        match self {
            ProtoError::LineTooLong => "too_large",
            ProtoError::InvalidJson(_) => "invalid_json",
            ProtoError::BadVersion(_) => "bad_version",
            ProtoError::UnknownMethod(_) => "unknown_method",
            ProtoError::InvalidParams(_) => "invalid_params",
            ProtoError::Timeout => "timeout",
            _ => "internal",
        }
    }
}

/// An agent lifecycle event forwarded by `flaude-ctl hook`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentEvent {
    pub tab_id: String,
    pub agent: String,
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Agent-provided session title (SPEC §3.8.1), sanitized by `flaude-ctl hook`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    /// Tool name from tool hooks (SPEC §3.8.3), sanitized by `flaude-ctl hook`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// `notification_type` of `Notification` hooks, sanitized by `flaude-ctl hook`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_type: Option<String>,
    /// `agent_id`: the sub-agent the hook fired in (SPEC §3.9.2); `None` for the parent agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// `agent_type` of the sub-agent (e.g. `Explore`), sanitized by `flaude-ctl hook`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    /// Background tasks still running when a `Stop` / `SubagentStop` arrived (SPEC §3.12.1):
    /// their types only. Empty when the event carried none or had no `background_tasks` field
    /// (older Claude versions, Codex), which behaves as "nothing in flight".
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_as_default"
    )]
    pub background: Vec<BackgroundTask>,
    /// Number of scheduled session crons reported by that event (SPEC §3.12.1); absent when
    /// the event carried no `session_crons` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crons: Option<u32>,
    /// `is_interrupt` of `PostToolUseFailure` (SPEC §3.12.4): the tool was aborted, so the
    /// event is not progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_interrupt: Option<bool>,
    /// `source` of a `SessionStart` hook (`startup`, `resume`, `clear`, `compact`), sanitized
    /// by `flaude-ctl hook`; absent for other events and for senders that predate the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// `transcript_path` of the hook input: the file Claude Code writes the session's
    /// transcript to. A path only, sanitized by `flaude-ctl hook`; never the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<String>,
    /// `agent_transcript_path` of a `SubagentStop`: the sub-agent's own transcript file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_transcript_path: Option<String>,
    /// Accepted for wire compatibility; raw payloads are no longer forwarded (SPEC §3.8.5).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub payload: Value,
}

/// One background task a `Stop` / `SubagentStop` reports (SPEC §3.12.1). Only the task type
/// and, for sub-agents, the agent type travel; the description, command and prompt fields of
/// the hook input are never read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTask {
    /// `background_tasks[].type` (`shell`, `subagent`, `monitor`, …), sanitized.
    #[serde(rename = "type")]
    pub kind: String,
    /// `agent_type` of a sub-agent task; absent for other types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
}

/// `null` and a missing field both mean "nothing" for an optional list (an older sender may
/// serialize an empty list as `null`).
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::Deserialize<'de>,
{
    let value = Option::<T>::deserialize(deserializer)?;
    Ok(value.unwrap_or_default())
}

/// `session.info` params (SPEC §3.11.4): what the Claude status line reported, typed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfoParams {
    pub tab_id: String,
    /// Agent whose status line ran (`claude`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// `session_name` from the status line (custom name or AI-generated title), sanitized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    /// Model display name, sanitized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabNewParams {
    /// Working directory of the new tab: an absolute path to an existing directory. Absent
    /// means inherit (the parent tab's directory, else the active tab's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Custom title; both ends clean it with [`crate::clean_title`] (control characters
    /// dropped, at most [`crate::MAX_TITLE_CHARS`] characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Nest the new tab under this tab (SPEC §3.9.5). Unknown ids create a top-level tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_tab_id: Option<String>,
    /// A command to type into the new tab's shell and submit, as if the user typed it
    /// (SPEC §3.9.5). At most [`MAX_RUN_BYTES`], no control characters (tab included).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabFocusParams {
    pub tab_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabRenameParams {
    pub tab_id: String,
    pub title: String,
}

/// `tab.pin` / `tab.unpin` params (SPEC §3.17.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabPinParams {
    pub tab_id: String,
}

/// Typed request (`method` + `params`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum Request {
    /// Boxed: the typed event is far larger than the other variants (clippy::large_enum_variant).
    #[serde(rename = "agent.event")]
    AgentEvent(Box<AgentEvent>),
    #[serde(rename = "tab.list")]
    TabList,
    #[serde(rename = "tab.new")]
    TabNew(TabNewParams),
    #[serde(rename = "tab.focus")]
    TabFocus(TabFocusParams),
    #[serde(rename = "tab.rename")]
    TabRename(TabRenameParams),
    #[serde(rename = "tab.pin")]
    TabPin(TabPinParams),
    #[serde(rename = "tab.unpin")]
    TabUnpin(TabPinParams),
    /// Typed fields of the Claude status line (SPEC §3.11.4), sent by `flaude-ctl statusline`.
    #[serde(rename = "session.info")]
    SessionInfo(SessionInfoParams),
    #[serde(rename = "ping")]
    Ping,
}

impl Request {
    pub fn method(&self) -> &'static str {
        match self {
            Request::AgentEvent(_) => "agent.event",
            Request::TabList => "tab.list",
            Request::TabNew(_) => "tab.new",
            Request::TabFocus(_) => "tab.focus",
            Request::TabRename(_) => "tab.rename",
            Request::TabPin(_) => "tab.pin",
            Request::TabUnpin(_) => "tab.unpin",
            Request::SessionInfo(_) => "session.info",
            Request::Ping => "ping",
        }
    }
}

const METHODS: &[&str] = &[
    "agent.event",
    "tab.list",
    "tab.new",
    "tab.focus",
    "tab.rename",
    "tab.pin",
    "tab.unpin",
    "session.info",
    "ping",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabInfo {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub status: String,
    pub active: bool,
    /// Agent running in the tab (`claude`, `codex`, `other`), from hooks or from process
    /// detection (SPEC §3.10); absent for a plain shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_kind: Option<String>,
    /// The tab this one was spawned under (SPEC §3.9.5); absent for a top-level tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// The tab is a pinned bookmark (SPEC §3.17.3).
    #[serde(default)]
    pub pinned: bool,
    /// The palette slot chosen in **Color ▸** (SPEC §3.16.2); absent for Automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabListResult {
    pub tabs: Vec<TabInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub v: u32,
    pub id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

impl Response {
    pub fn ok(id: impl Into<String>, result: Option<Value>) -> Self {
        Response {
            v: PROTOCOL_VERSION,
            id: id.into(),
            ok: true,
            result,
            error: None,
        }
    }
    pub fn err(id: impl Into<String>, code: impl Into<String>, message: impl Into<String>) -> Self {
        Response {
            v: PROTOCOL_VERSION,
            id: id.into(),
            ok: false,
            result: None,
            error: Some(ErrorBody {
                code: code.into(),
                message: message.into(),
            }),
        }
    }
    pub fn from_proto_error(id: impl Into<String>, e: &ProtoError) -> Self {
        Self::err(id, e.code(), e.to_string())
    }
    /// Convert to `Ok(result)` / `Err(ProtoError::Remote)`.
    pub fn into_result(self) -> Result<Option<Value>, ProtoError> {
        if self.ok {
            Ok(self.result)
        } else {
            Err(ProtoError::Remote(self.error.unwrap_or(ErrorBody {
                code: "internal".into(),
                message: "error response without body".into(),
            })))
        }
    }
    /// Deserialize the result into a typed value.
    pub fn result_as<T: serde::de::DeserializeOwned>(self) -> Result<T, ProtoError> {
        let v = self.into_result()?.unwrap_or(Value::Null);
        serde_json::from_value(v).map_err(|e| ProtoError::InvalidJson(e.to_string()))
    }
}

/// Encode a request line (no trailing newline) with the given id.
pub fn encode_request(id: &str, req: &Request) -> Result<String, ProtoError> {
    let mut v = serde_json::to_value(req).map_err(|e| ProtoError::InvalidJson(e.to_string()))?;
    let obj = v.as_object_mut().expect("request serializes to an object");
    obj.insert("v".into(), PROTOCOL_VERSION.into());
    obj.insert("id".into(), id.into());
    serde_json::to_string(&v).map_err(|e| ProtoError::InvalidJson(e.to_string()))
}

pub fn encode_response(resp: &Response) -> String {
    serde_json::to_string(resp).expect("response serializes")
}

/// Parse a request line. On failure returns the (best-effort) request id plus the error so the
/// caller can answer with an error response instead of dropping the connection.
pub fn parse_request(line: &str) -> Result<(String, Request), (String, ProtoError)> {
    let value: Value = serde_json::from_str(line)
        .map_err(|e| (String::new(), ProtoError::InvalidJson(e.to_string())))?;
    let Some(obj) = value.as_object() else {
        return Err((
            String::new(),
            ProtoError::InvalidJson("expected a JSON object".into()),
        ));
    };
    let id = match obj.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    match obj.get("v").and_then(Value::as_u64) {
        Some(v) if v == PROTOCOL_VERSION as u64 => {}
        Some(v) => return Err((id, ProtoError::BadVersion(v))),
        None => return Err((id, ProtoError::InvalidJson("missing \"v\"".into()))),
    }
    let method = match obj.get("method").and_then(Value::as_str) {
        Some(m) => m.to_string(),
        None => return Err((id, ProtoError::InvalidJson("missing \"method\"".into()))),
    };
    if !METHODS.contains(&method.as_str()) {
        return Err((id, ProtoError::UnknownMethod(method)));
    }
    let mut tagged = serde_json::Map::new();
    tagged.insert("method".into(), Value::String(method));
    if let Some(p) = obj.get("params") {
        tagged.insert("params".into(), p.clone());
    }
    match serde_json::from_value::<Request>(Value::Object(tagged)) {
        Ok(r) => Ok((id, r)),
        Err(e) => Err((id, ProtoError::InvalidParams(e.to_string()))),
    }
}

pub fn parse_response(line: &str) -> Result<Response, ProtoError> {
    serde_json::from_str(line).map_err(|e| ProtoError::InvalidJson(e.to_string()))
}

/// Read one `\n`-terminated line, enforcing [`MAX_LINE_BYTES`]. `Ok(None)` on clean EOF.
/// An oversize line yields `LineTooLong` (the remainder is not consumed).
pub fn read_line_limited<R: BufRead>(r: &mut R) -> Result<Option<String>, ProtoError> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let chunk = match r.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(ProtoError::Timeout);
            }
            Err(e) => return Err(e.into()),
        };
        if chunk.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break; // EOF without newline: treat as a final line
        }
        match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => {
                buf.extend_from_slice(&chunk[..i]);
                r.consume(i + 1);
                break;
            }
            None => {
                let n = chunk.len();
                buf.extend_from_slice(chunk);
                r.consume(n);
            }
        }
        if buf.len() >= MAX_LINE_BYTES {
            return Err(ProtoError::LineTooLong);
        }
    }
    if buf.len() >= MAX_LINE_BYTES {
        return Err(ProtoError::LineTooLong);
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| ProtoError::InvalidJson("invalid utf-8".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::io::Cursor;

    fn rt(req: Request) {
        let line = encode_request("abc", &req).unwrap();
        assert!(!line.contains('\n'));
        let (id, back) = parse_request(&line).unwrap();
        assert_eq!(id, "abc");
        assert_eq!(back, req);
    }

    #[test]
    fn round_trips() {
        rt(Request::Ping);
        rt(Request::TabList);
        rt(Request::TabNew(TabNewParams {
            cwd: Some("/tmp".into()),
            title: None,
            parent_tab_id: Some("parent".into()),
            run: Some("echo hi".into()),
        }));
        rt(Request::TabNew(TabNewParams {
            cwd: None,
            title: None,
            parent_tab_id: None,
            run: None,
        }));
        rt(Request::TabFocus(TabFocusParams { tab_id: "t".into() }));
        rt(Request::TabRename(TabRenameParams {
            tab_id: "t".into(),
            title: "x".into(),
        }));
        rt(Request::AgentEvent(Box::new(AgentEvent {
            tab_id: "t".into(),
            agent: "claude".into(),
            event: "Stop".into(),
            session_id: Some("s".into()),
            session_title: None,
            tool_name: None,
            notification_type: None,
            agent_id: None,
            agent_type: None,
            background: Vec::new(),
            crons: None,
            is_interrupt: None,
            source: None,
            transcript_path: None,
            agent_transcript_path: None,
            payload: json!({"a": 1}),
        })));
        rt(Request::SessionInfo(SessionInfoParams {
            tab_id: "t".into(),
            agent: Some("claude".into()),
            session_id: Some("s".into()),
            session_name: Some("Auth refactor".into()),
            model: Some("Opus".into()),
        }));
        rt(Request::SessionInfo(SessionInfoParams {
            tab_id: "t".into(),
            agent: None,
            session_id: None,
            session_name: None,
            model: None,
        }));
    }

    #[test]
    fn agent_event_typed_fields_round_trip() {
        let event = AgentEvent {
            tab_id: "t".into(),
            agent: "claude".into(),
            event: "PreToolUse".into(),
            session_id: Some("s1".into()),
            session_title: Some("Refactor auth middleware".into()),
            tool_name: Some("Edit".into()),
            notification_type: None,
            agent_id: Some("agent-abc123".into()),
            agent_type: Some("Explore".into()),
            background: Vec::new(),
            crons: None,
            is_interrupt: None,
            source: None,
            transcript_path: None,
            agent_transcript_path: None,
            payload: Value::Null,
        };
        let line = encode_request("abc", &Request::AgentEvent(Box::new(event.clone()))).unwrap();
        // A null payload is not sent (SPEC §3.8.5).
        assert!(!line.contains("payload"));
        assert!(line.contains("session_title") && line.contains("tool_name"));
        assert!(line.contains("agent_id") && line.contains("agent_type"));
        assert!(!line.contains("background") && !line.contains("is_interrupt"));
        let (_, Request::AgentEvent(back)) = parse_request(&line).unwrap() else {
            panic!("expected an agent.event");
        };
        assert_eq!(*back, event);
    }

    #[test]
    fn legacy_events_with_payload_still_parse() {
        let line = r#"{"v":1,"id":"r1","method":"agent.event","params":{"tab_id":"u","agent":"claude","event":"Stop","session_id":"s","payload":{"x":1}}}"#;
        let (_, Request::AgentEvent(e)) = parse_request(line).unwrap() else {
            panic!("expected an agent.event");
        };
        assert_eq!(e.payload["x"], 1);
        assert_eq!(e.session_title, None);
        assert_eq!(e.tool_name, None);
        // Old messages predate the sub-agent fields (SPEC §3.9.2); they still parse.
        assert_eq!(e.agent_id, None);
        assert_eq!(e.agent_type, None);
        // ... and the background-work fields (SPEC §3.12.1): no field means nothing in flight.
        assert!(e.background.is_empty());
        assert_eq!(e.crons, None);
        assert_eq!(e.is_interrupt, None);
        assert_eq!(e.source, None);
    }

    #[test]
    fn session_start_source_round_trips() {
        let mut event = AgentEvent {
            tab_id: "t".into(),
            agent: "claude".into(),
            event: "SessionStart".into(),
            session_id: None,
            session_title: None,
            tool_name: None,
            notification_type: None,
            agent_id: None,
            agent_type: None,
            background: Vec::new(),
            crons: None,
            is_interrupt: None,
            source: Some("compact".into()),
            transcript_path: None,
            agent_transcript_path: None,
            payload: Value::Null,
        };
        let line = encode_request("abc", &Request::AgentEvent(Box::new(event.clone()))).unwrap();
        assert!(line.contains("\"source\":\"compact\""));
        let (_, Request::AgentEvent(back)) = parse_request(&line).unwrap() else {
            panic!("expected an agent.event");
        };
        assert_eq!(*back, event);
        // not sent when absent
        event.source = None;
        let line = encode_request("abc", &Request::AgentEvent(Box::new(event))).unwrap();
        assert!(!line.contains("source"));
    }

    #[test]
    fn background_fields_round_trip_and_old_events_parse_as_empty() {
        let mut event = AgentEvent {
            tab_id: "t".into(),
            agent: "claude".into(),
            event: "Stop".into(),
            session_id: Some("s".into()),
            session_title: None,
            tool_name: None,
            notification_type: None,
            agent_id: None,
            agent_type: None,
            background: vec![BackgroundTask {
                kind: "subagent".into(),
                agent_type: Some("Explore".into()),
            }],
            crons: Some(2),
            is_interrupt: None,
            source: None,
            transcript_path: None,
            agent_transcript_path: None,
            payload: Value::Null,
        };
        let line = encode_request("abc", &Request::AgentEvent(Box::new(event.clone()))).unwrap();
        // (the field order inside an object is not part of the protocol)
        assert!(line.contains(r#""type":"subagent""#), "{line}");
        assert!(line.contains(r#""agent_type":"Explore""#), "{line}");
        assert!(line.contains(r#""crons":2"#), "{line}");
        let (_, Request::AgentEvent(back)) = parse_request(&line).unwrap() else {
            panic!("expected an agent.event");
        };
        assert_eq!(*back, event);
        // a task without an agent type sends no null
        event.background = vec![BackgroundTask {
            kind: "shell".into(),
            agent_type: None,
        }];
        let line = encode_request("abc", &Request::AgentEvent(Box::new(event.clone()))).unwrap();
        assert!(
            line.contains(r#""type":"shell""#) && !line.contains("agent_type"),
            "{line}"
        );
        let (_, Request::AgentEvent(back)) = parse_request(&line).unwrap() else {
            panic!("expected an agent.event");
        };
        assert_eq!(*back, event);
        let legacy = r#"{"v":1,"id":"r1","method":"agent.event","params":{"tab_id":"u","agent":"claude","event":"Stop","background":null,"crons":null}}"#;
        let parsed = parse_request(legacy);
        let (_, Request::AgentEvent(back)) = parsed.unwrap() else {
            panic!("expected an agent.event");
        };
        assert!(back.background.is_empty());
        assert_eq!(back.crons, None);
    }

    #[test]
    fn session_info_requires_a_tab_id_and_keeps_its_fields() {
        let line = r#"{"v":1,"id":"r1","method":"session.info","params":{"tab_id":"u","agent":"claude","session_id":"s1","session_name":"Auth refactor","model":"Opus"}}"#;
        let (id, request) = parse_request(line).unwrap();
        assert_eq!(id, "r1");
        let Request::SessionInfo(params) = request else {
            panic!("expected a session.info");
        };
        assert_eq!(params.tab_id, "u");
        assert_eq!(params.session_name.as_deref(), Some("Auth refactor"));
        assert_eq!(params.model.as_deref(), Some("Opus"));
        // every field but tab_id is optional
        let line = r#"{"v":1,"id":"r1","method":"session.info","params":{"tab_id":"u"}}"#;
        assert!(matches!(
            parse_request(line).unwrap().1,
            Request::SessionInfo(SessionInfoParams {
                tab_id: _,
                agent: None,
                session_id: None,
                session_name: None,
                model: None
            })
        ));
        let (_, error) =
            parse_request(r#"{"v":1,"id":"r1","method":"session.info","params":{}}"#).unwrap_err();
        assert!(matches!(error, ProtoError::InvalidParams(_)));
    }

    #[test]
    fn old_tab_new_requests_still_parse() {
        let line = r#"{"v":1,"id":"p","method":"tab.new","params":{"cwd":"/tmp","title":"x"}}"#;
        let (_, request) = parse_request(line).unwrap();
        let Request::TabNew(params) = request else {
            panic!("expected a tab.new");
        };
        assert_eq!(params.cwd.as_deref(), Some("/tmp"));
        assert_eq!(params.title.as_deref(), Some("x"));
        assert_eq!(params.parent_tab_id, None);
        assert_eq!(params.run, None);
    }

    #[test]
    fn tab_info_reports_an_optional_parent() {
        let with_parent = TabInfo {
            id: "a".into(),
            title: "t".into(),
            cwd: "/".into(),
            status: "idle".into(),
            active: false,
            agent_kind: None,
            parent_id: Some("p".into()),
            pinned: true,
            color: Some(3),
        };
        let text = serde_json::to_string(&with_parent).unwrap();
        assert!(text.contains(r#""parent_id":"p""#), "{text}");
        assert!(text.contains(r#""pinned":true"#), "{text}");
        assert!(text.contains(r#""color":3"#), "{text}");
        assert_eq!(serde_json::from_str::<TabInfo>(&text).unwrap(), with_parent);
        // an older sender omits the fields: they parse as unpinned and Automatic
        let old = r#"{"id":"a","title":"t","cwd":"/","status":"idle","active":false}"#;
        let info: TabInfo = serde_json::from_str(old).unwrap();
        assert_eq!(info.parent_id, None);
        assert!(!info.pinned);
        assert_eq!(info.color, None);
    }

    #[test]
    fn pin_requests_round_trip_and_need_a_tab_id() {
        rt(Request::TabPin(TabPinParams { tab_id: "t".into() }));
        rt(Request::TabUnpin(TabPinParams { tab_id: "t".into() }));
        let line = r#"{"v":1,"id":"p","method":"tab.pin","params":{"tab_id":"t"}}"#;
        let (_, request) = parse_request(line).unwrap();
        assert_eq!(
            request,
            Request::TabPin(TabPinParams { tab_id: "t".into() })
        );
        let (_, error) =
            parse_request(r#"{"v":1,"id":"p","method":"tab.unpin","params":{}}"#).unwrap_err();
        assert!(matches!(error, ProtoError::InvalidParams(_)));
    }

    #[test]
    fn spec_example_parses() {
        let line = r#"{"v":1,"id":"r1","method":"agent.event","params":{"tab_id":"u","agent":"claude","event":"Stop","session_id":"s","payload":{"x":1}}}"#;
        let (id, r) = parse_request(line).unwrap();
        assert_eq!(id, "r1");
        assert!(matches!(r, Request::AgentEvent(e) if e.event == "Stop"));
        // ping without params
        assert!(matches!(
            parse_request(r#"{"v":1,"id":"p","method":"ping"}"#)
                .unwrap()
                .1,
            Request::Ping
        ));
        // tab.new with empty params
        assert!(parse_request(r#"{"v":1,"id":"p","method":"tab.new","params":{}}"#).is_ok());
    }

    fn parse_error(line: &str) -> (String, ProtoError) {
        parse_request(line).unwrap_err()
    }

    #[test]
    fn unknown_method_keeps_request_id() {
        let (id, error) = parse_error(r#"{"v":1,"id":"z","method":"nope"}"#);
        assert_eq!(id, "z");
        assert!(matches!(error, ProtoError::UnknownMethod(m) if m == "nope"));
    }

    #[test]
    fn malformed_json_is_rejected() {
        assert!(matches!(
            parse_error("not json").1,
            ProtoError::InvalidJson(_)
        ));
        assert!(matches!(parse_error("[1]").1, ProtoError::InvalidJson(_)));
        assert!(matches!(
            parse_error(r#"{"v":1,"id":"q"}"#).1,
            ProtoError::InvalidJson(_)
        ));
    }

    #[test]
    fn wrong_version_is_rejected() {
        let (id, error) = parse_error(r#"{"v":2,"id":"q","method":"ping"}"#);
        assert_eq!(id, "q");
        assert!(matches!(error, ProtoError::BadVersion(2)));
    }

    #[test]
    fn missing_params_are_rejected() {
        let (_, error) = parse_error(r#"{"v":1,"id":"q","method":"tab.focus","params":{}}"#);
        assert!(matches!(error, ProtoError::InvalidParams(_)));
    }

    #[test]
    fn response_shapes() {
        let ok = Response::ok("1", None);
        assert_eq!(encode_response(&ok), r#"{"v":1,"id":"1","ok":true}"#);
        let er = Response::err("1", "c", "m");
        let line = encode_response(&er);
        assert_eq!(parse_response(&line).unwrap(), er);
        assert!(matches!(er.into_result(), Err(ProtoError::Remote(_))));
    }

    #[test]
    fn line_reader() {
        let mut c = Cursor::new(b"a\nb\n".to_vec());
        assert_eq!(read_line_limited(&mut c).unwrap().as_deref(), Some("a"));
        assert_eq!(read_line_limited(&mut c).unwrap().as_deref(), Some("b"));
        assert_eq!(read_line_limited(&mut c).unwrap(), None);
        let mut c = Cursor::new(b"tail".to_vec());
        assert_eq!(read_line_limited(&mut c).unwrap().as_deref(), Some("tail"));
    }

    #[test]
    fn oversize_line() {
        let mut data = vec![b'x'; MAX_LINE_BYTES + 10];
        data.push(b'\n');
        let mut c = Cursor::new(data);
        assert!(matches!(
            read_line_limited(&mut c),
            Err(ProtoError::LineTooLong)
        ));
        // exactly at limit (incl. newline) is fine
        let mut data = vec![b'x'; MAX_LINE_BYTES - 1];
        data.push(b'\n');
        let mut c = Cursor::new(data);
        assert!(read_line_limited(&mut c).unwrap().is_some());
    }
}
