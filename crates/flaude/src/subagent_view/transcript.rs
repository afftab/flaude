//! Reading a Claude Code transcript for the sub-agent viewer (SPEC §3.18): finding a
//! sub-agent's file from the paths the hooks named, and turning its JSONL lines into plain
//! entries a view can print. Pure: it reads files only where it says so, keeps nothing, logs
//! nothing, and skips every line it does not understand, because the format belongs to Claude
//! Code and may change between versions.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// The most bytes read from the end of a transcript (a long session can be many megabytes).
pub const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;
/// Longest text kept for one prompt or reply, in characters.
const MAX_TEXT_CHARS: usize = 4000;
/// Longest one-line summary of a tool call or result, in characters.
const MAX_SUMMARY_CHARS: usize = 160;

/// One thing to show, in transcript order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// What the agent was asked (the first user message is the task Claude gave it).
    Prompt(String),
    /// What the agent said.
    Reply(String),
    /// A tool the agent called: its name and a one-line summary of the arguments.
    Tool { name: String, summary: String },
    /// A tool's result, as one line; `error` marks a failure.
    Result { summary: String, error: bool },
}

/// The transcript file of sub-agent `agent_id`: the file its `SubagentStop` named, else the
/// `subagents/` folder beside the session's transcript (`<session>/subagents/agent-<id>.jsonl`,
/// or any file there whose name contains the id). `None` when nothing matches.
pub fn locate(
    session_transcript: Option<&Path>,
    explicit: Option<&Path>,
    agent_id: &str,
) -> Option<PathBuf> {
    if let Some(path) = explicit.filter(|path| path.is_file()) {
        return Some(path.to_path_buf());
    }
    if agent_id.is_empty() || agent_id.contains('/') {
        return None;
    }
    let folder = session_transcript?.with_extension("").join("subagents");
    for name in [
        format!("agent-{agent_id}.jsonl"),
        format!("{agent_id}.jsonl"),
    ] {
        let candidate = folder.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let wanted = agent_id.to_string();
    std::fs::read_dir(&folder)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(&wanted))
        })
}

/// The text of `path`, at most the last [`MAX_READ_BYTES`]; a cut-off first line is dropped.
pub fn read_tail(path: &Path) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    let start = length.saturating_sub(MAX_READ_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if start == 0 {
        return Ok(text);
    }
    Ok(text
        .split_once('\n')
        .map(|(_, rest)| rest.to_string())
        .unwrap_or_default())
}

/// Every entry of a whole transcript, lines it cannot read skipped.
pub fn parse(text: &str) -> Vec<Entry> {
    text.lines().flat_map(parse_line).collect()
}

/// Every entry of a worker's `events.jsonl` (SPEC §3.19.13), lines it cannot read skipped.
pub fn parse_feed(text: &str) -> Vec<Entry> {
    text.lines()
        .flat_map(flaude_ctl::jobs::feed::parse_prime_line)
        .map(Entry::from)
        .collect()
}

impl From<flaude_ctl::jobs::feed::FeedEntry> for Entry {
    fn from(entry: flaude_ctl::jobs::feed::FeedEntry) -> Entry {
        use flaude_ctl::jobs::feed::FeedEntry;
        match entry {
            FeedEntry::Prompt(text) => Entry::Prompt(text),
            FeedEntry::Reply(text) => Entry::Reply(text),
            FeedEntry::Tool { name, summary } => Entry::Tool { name, summary },
            FeedEntry::Result { summary, error } => Entry::Result { summary, error },
        }
    }
}

/// The entries of one JSONL line: none for a line that is not JSON or not a message.
pub fn parse_line(line: &str) -> Vec<Entry> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    let role = value
        .get("message")
        .and_then(|message| message.get("role"))
        .and_then(Value::as_str)
        .or_else(|| value.get("type").and_then(Value::as_str));
    let content = value
        .get("message")
        .and_then(|message| message.get("content"));
    match (role, content) {
        (Some("user"), Some(content)) => user_entries(content),
        (Some("assistant"), Some(content)) => assistant_entries(content),
        _ => Vec::new(),
    }
}

/// User lines carry the prompt as text, or the results of the agent's tool calls.
fn user_entries(content: &Value) -> Vec<Entry> {
    if let Some(text) = content.as_str() {
        return clipped(text, MAX_TEXT_CHARS)
            .map(Entry::Prompt)
            .into_iter()
            .collect();
    }
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    blocks.iter().filter_map(user_block).collect()
}

fn user_block(block: &Value) -> Option<Entry> {
    match block.get("type").and_then(Value::as_str)? {
        "text" => clipped(block.get("text")?.as_str()?, MAX_TEXT_CHARS).map(Entry::Prompt),
        "tool_result" => {
            let error = block
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let summary = one_line(&result_text(block.get("content")?), MAX_SUMMARY_CHARS);
            Some(Entry::Result { summary, error })
        }
        _ => None,
    }
}

/// Assistant lines carry text and tool calls (thinking blocks are not shown).
fn assistant_entries(content: &Value) -> Vec<Entry> {
    if let Some(text) = content.as_str() {
        return clipped(text, MAX_TEXT_CHARS)
            .map(Entry::Reply)
            .into_iter()
            .collect();
    }
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    blocks.iter().filter_map(assistant_block).collect()
}

fn assistant_block(block: &Value) -> Option<Entry> {
    match block.get("type").and_then(Value::as_str)? {
        "text" => clipped(block.get("text")?.as_str()?, MAX_TEXT_CHARS).map(Entry::Reply),
        "tool_use" => {
            let name = block.get("name")?.as_str()?.to_string();
            let summary = tool_summary(block.get("input"));
            Some(Entry::Tool { name, summary })
        }
        _ => None,
    }
}

/// A tool result's content is a string, or a list of `{type: text, text}` blocks.
fn result_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    content
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// The argument that says what a tool call is about: a path, a command, a pattern, a URL, or
/// a description, in that order of preference; empty when none of them is there.
fn tool_summary(input: Option<&Value>) -> String {
    let Some(input) = input else {
        return String::new();
    };
    for key in [
        "file_path",
        "path",
        "notebook_path",
        "command",
        "pattern",
        "url",
        "query",
        "description",
        "prompt",
    ] {
        if let Some(text) = input.get(key).and_then(Value::as_str) {
            return one_line(text, MAX_SUMMARY_CHARS);
        }
    }
    String::new()
}

/// `text` collapsed to one line (whitespace runs become one space) and cut to `max` characters
/// with an ellipsis.
fn one_line(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        return collapsed;
    }
    let cut: String = collapsed.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// `text` trimmed and cut to `max` characters with an ellipsis; `None` when nothing is left.
fn clipped(text: &str, max: usize) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= max {
        return Some(trimmed.to_string());
    }
    let cut: String = trimmed.chars().take(max.saturating_sub(1)).collect();
    Some(format!("{cut}…"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = concat!(
        r#"{"type":"user","message":{"role":"user","content":"Scan the repo structure"}}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"I will list the files."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls -la\n  src","description":"List"}}]}}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"a\nb\nc"}]}}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"/repo/README.md"}}]}}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":[{"type":"text","text":"no such file"}]}]}}"#,
        "\n",
        r#"{"type":"summary","summary":"ignored"}"#,
        "\n",
        "this line is not json\n",
    );

    #[test]
    fn a_transcript_reads_as_prompt_replies_tools_and_results() {
        let entries = parse(SAMPLE);
        assert_eq!(
            entries,
            vec![
                Entry::Prompt("Scan the repo structure".into()),
                Entry::Reply("I will list the files.".into()),
                Entry::Tool {
                    name: "Bash".into(),
                    summary: "ls -la src".into()
                },
                Entry::Result {
                    summary: "a b c".into(),
                    error: false
                },
                Entry::Tool {
                    name: "Read".into(),
                    summary: "/repo/README.md".into()
                },
                Entry::Result {
                    summary: "no such file".into(),
                    error: true
                },
            ]
        );
    }

    #[test]
    fn lines_it_does_not_understand_are_skipped_never_fatal() {
        assert!(parse_line("").is_empty());
        assert!(parse_line("{not json").is_empty());
        assert!(parse_line(r#"{"type":"summary"}"#).is_empty());
        assert!(parse_line(r#"{"type":"user","message":{"role":"user"}}"#).is_empty());
        assert!(parse_line(r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"future_block"}]}}"#).is_empty());
    }

    #[test]
    fn long_text_and_summaries_are_cut_with_an_ellipsis() {
        let long = "x".repeat(10_000);
        let line = format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","content":"{long}"}}}}"#
        );
        let Some(Entry::Reply(text)) = parse_line(&line).into_iter().next() else {
            panic!("expected a reply");
        };
        assert_eq!(text.chars().count(), MAX_TEXT_CHARS);
        assert!(text.ends_with('…'));
        let summary = one_line(&"word ".repeat(100), 20);
        assert_eq!(summary.chars().count(), 20);
    }

    #[test]
    fn a_tool_call_names_its_most_telling_argument() {
        let input: Value = serde_json::from_str(r#"{"pattern":"TODO","path":"/src"}"#).unwrap();
        assert_eq!(tool_summary(Some(&input)), "/src", "a path beats a pattern");
        let input: Value = serde_json::from_str(r#"{"pattern":"TODO"}"#).unwrap();
        assert_eq!(tool_summary(Some(&input)), "TODO");
        assert_eq!(tool_summary(None), "");
    }

    #[test]
    fn the_agent_file_is_found_from_the_session_path_or_the_explicit_one() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("s1.jsonl");
        std::fs::write(&session, "").unwrap();
        let folder = dir.path().join("s1").join("subagents");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("agent-a1.jsonl");
        std::fs::write(&file, SAMPLE).unwrap();
        assert_eq!(locate(Some(&session), None, "a1"), Some(file.clone()));
        // a different naming still matches on the id
        let odd = folder.join("sidechain-b2-x.jsonl");
        std::fs::write(&odd, "").unwrap();
        assert_eq!(locate(Some(&session), None, "b2"), Some(odd));
        // an explicit file wins, and a missing one falls back
        assert_eq!(
            locate(Some(&session), Some(&file), "zzz"),
            Some(file.clone())
        );
        let gone = dir.path().join("gone.jsonl");
        assert_eq!(locate(Some(&session), Some(&gone), "a1"), Some(file));
        assert_eq!(locate(Some(&session), None, "nope"), None);
        assert_eq!(locate(None, None, "a1"), None);
    }

    #[test]
    fn an_agent_id_cannot_walk_out_of_the_subagents_folder() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("s1.jsonl");
        std::fs::write(dir.path().join("secret.jsonl"), "x").unwrap();
        assert_eq!(locate(Some(&session), None, "../../secret"), None);
        assert_eq!(locate(Some(&session), None, ""), None);
    }

    #[test]
    fn a_long_transcript_is_read_from_its_end_without_a_broken_first_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.jsonl");
        let line = format!(
            r#"{{"type":"user","message":{{"role":"user","content":"{}"}}}}"#,
            "y".repeat(1000)
        );
        let count = (MAX_READ_BYTES as usize / (line.len() + 1)) + 50;
        std::fs::write(&path, vec![line.clone(); count].join("\n")).unwrap();
        let text = read_tail(&path).unwrap();
        assert!(text.len() as u64 <= MAX_READ_BYTES);
        assert!(text.lines().all(|l| l == line), "every kept line is whole");
    }
}
