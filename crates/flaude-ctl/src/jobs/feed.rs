//! The live feed of a worker (SPEC §3.19.13): what a harness that streams JSON events is
//! doing, as plain entries. `run-job` turns each stdout line into entries as it arrives, shows
//! them on the terminal, and keeps the raw lines in `events.jsonl` so the viewer can read the
//! same feed. Only the Prime Agent stream (`prime-agent --mode json`) is understood so far;
//! every other harness keeps the plain stdout behaviour. Lines the parser does not know are
//! skipped, because the stream format belongs to the tool and may change.

use serde_json::Value;

/// Longest one-line summary of a tool call or result, in characters.
const MAX_SUMMARY_CHARS: usize = 160;
/// Longest reply or prompt kept, in characters.
const MAX_TEXT_CHARS: usize = 4000;

/// One thing the worker did, in stream order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedEntry {
    /// What the worker was asked.
    Prompt(String),
    /// What the worker said.
    Reply(String),
    /// A tool the worker started: its name and a one-line summary of the arguments.
    Tool { name: String, summary: String },
    /// A tool's result as one line; `error` marks a failure.
    Result { summary: String, error: bool },
}

/// Whether `template` runs the Prime Agent in its JSON event mode.
pub fn is_prime_stream(template: &str) -> bool {
    let words: Vec<&str> = template.split_whitespace().collect();
    let runs_prime = words.iter().any(|word| word.ends_with("prime-agent"));
    let json_mode = words
        .windows(2)
        .any(|pair| pair[0] == "--mode" && pair[1] == "json");
    runs_prime && json_mode
}

/// The entries of one stream line; none for a line that is not a known event.
pub fn parse_prime_line(line: &str) -> Vec<FeedEntry> {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    match event.get("type").and_then(Value::as_str) {
        Some("message_end") => message_entries(&event),
        Some("tool_execution_start") => tool_started(&event).into_iter().collect(),
        Some("tool_execution_end") => vec![tool_ended(&event)],
        _ => Vec::new(),
    }
}

/// A finished message: the task (user) or what the worker said (assistant). Tool results and
/// custom messages are shown through the tool events instead.
fn message_entries(event: &Value) -> Vec<FeedEntry> {
    let Some(message) = event.get("message") else {
        return Vec::new();
    };
    let role = message.get("role").and_then(Value::as_str);
    let text = text_of(message.get("content"));
    let Some(text) = clipped(&text) else {
        return Vec::new();
    };
    match role {
        Some("user") => vec![FeedEntry::Prompt(text)],
        Some("assistant") => vec![FeedEntry::Reply(text)],
        _ => Vec::new(),
    }
}

/// The text blocks of a message's content, joined; thinking and tool-call blocks are left out.
fn text_of(content: Option<&Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut parts = Vec::new();
    for block in blocks {
        let is_text = block.get("type").and_then(Value::as_str) == Some("text");
        if !is_text {
            continue;
        }
        if let Some(text) = block.get("text").and_then(Value::as_str) {
            parts.push(text);
        }
    }
    parts.join("\n")
}

fn tool_started(event: &Value) -> Option<FeedEntry> {
    let name = event.get("toolName")?.as_str()?.to_string();
    let summary = tool_summary(event.get("args"));
    Some(FeedEntry::Tool { name, summary })
}

fn tool_ended(event: &Value) -> FeedEntry {
    let error = event
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let content = event.get("result").and_then(|result| result.get("content"));
    let summary = one_line(&text_of(content));
    FeedEntry::Result { summary, error }
}

/// The argument that says what a call is about: code, a command, a path, a pattern, a URL.
fn tool_summary(args: Option<&Value>) -> String {
    let Some(args) = args else {
        return String::new();
    };
    for key in [
        "command",
        "code",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
    ] {
        if let Some(text) = args.get(key).and_then(Value::as_str) {
            return one_line(text);
        }
    }
    String::new()
}

/// `text` as one line (whitespace runs collapsed), cut at [`MAX_SUMMARY_CHARS`].
fn one_line(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= MAX_SUMMARY_CHARS {
        return collapsed;
    }
    let cut: String = collapsed.chars().take(MAX_SUMMARY_CHARS - 1).collect();
    format!("{cut}…")
}

/// `text` trimmed and cut at [`MAX_TEXT_CHARS`]; `None` when nothing is left.
fn clipped(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= MAX_TEXT_CHARS {
        return Some(trimmed.to_string());
    }
    let cut: String = trimmed.chars().take(MAX_TEXT_CHARS - 1).collect();
    Some(format!("{cut}…"))
}

/// An entry as the terminal shows it (ends with a newline).
pub fn terminal_text(entry: &FeedEntry) -> String {
    match entry {
        FeedEntry::Prompt(_) => String::new(),
        FeedEntry::Reply(text) => format!("{text}\n"),
        FeedEntry::Tool { name, summary } => format!("▸ {name}  {summary}\n"),
        FeedEntry::Result { summary, error } => {
            let shown = if summary.is_empty() {
                "(no output)"
            } else {
                summary
            };
            let mark = if *error { "✗" } else { "↳" };
            format!("   {mark} {shown}\n")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_prime_agent_json_template_streams() {
        assert!(is_prime_stream("prime-agent -p --mode json {prompt}"));
        assert!(is_prime_stream("/x/prime-agent --mode json -p {prompt}"));
        assert!(!is_prime_stream("prime-agent -p {prompt}"));
        assert!(!is_prime_stream("claude -p --mode json {prompt}"));
    }

    #[test]
    fn a_stream_reads_as_task_tools_results_and_replies() {
        let lines = [
            r#"{"type":"agent_start"}"#,
            r#"{"type":"message_end","message":{"role":"custom","content":"digest"}}"#,
            r#"{"type":"message_end","message":{"role":"user","content":[{"type":"text","text":"run echo"}]}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hm"},{"type":"toolCall","name":"python_repl"}]}}"#,
            r#"{"type":"tool_execution_start","toolName":"python_repl","args":{"code":"r = await bash(\"echo hi\")\nprint(r)"}}"#,
            r#"{"type":"tool_execution_end","toolName":"python_repl","result":{"content":[{"type":"text","text":"hi\n 0\n"}]},"isError":false}"#,
            r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"done"}]}}"#,
            "not json",
        ];
        let entries: Vec<FeedEntry> = lines.iter().flat_map(|l| parse_prime_line(l)).collect();
        assert_eq!(
            entries,
            vec![
                FeedEntry::Prompt("run echo".into()),
                FeedEntry::Tool {
                    name: "python_repl".into(),
                    summary: "r = await bash(\"echo hi\") print(r)".into()
                },
                FeedEntry::Result {
                    summary: "hi 0".into(),
                    error: false
                },
                FeedEntry::Reply("done".into()),
            ]
        );
    }

    #[test]
    fn the_terminal_shows_tools_results_and_replies_but_not_the_prompt() {
        assert_eq!(terminal_text(&FeedEntry::Prompt("x".into())), "");
        assert_eq!(terminal_text(&FeedEntry::Reply("ok".into())), "ok\n");
        let tool = FeedEntry::Tool {
            name: "bash".into(),
            summary: "ls".into(),
        };
        assert_eq!(terminal_text(&tool), "▸ bash  ls\n");
        let failed = FeedEntry::Result {
            summary: String::new(),
            error: true,
        };
        assert_eq!(terminal_text(&failed), "   ✗ (no output)\n");
    }
}
