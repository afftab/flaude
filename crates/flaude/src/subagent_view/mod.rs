//! The sub-agent viewer (SPEC §3.18): clicking a sub-agent row opens its transcript in a panel
//! beside the terminal. This module holds the pure parts: where the file is, how its entries
//! become styled text. The panel itself is `window/viewer.rs`.

pub mod transcript;

use transcript::Entry;

/// How a run of text is drawn; the panel maps each style to a theme colour and font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// A small label: `TASK`, `AGENT`.
    Label,
    /// What was asked or said.
    Body,
    /// A tool's name.
    ToolName,
    /// A tool's arguments, or its result.
    Detail,
    /// A failed tool result.
    Error,
    /// A message about the viewer itself ("waiting for the transcript").
    Notice,
}

/// One run of text in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

fn span(text: impl Into<String>, style: Style) -> Span {
    Span {
        text: text.into(),
        style,
    }
}

/// The document for `entries`: the first prompt is the task the agent was given, replies are
/// plain text, a tool call is its name and a one-line summary, and its result hangs under it.
pub fn render(entries: &[Entry]) -> Vec<Span> {
    let mut spans = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            spans.push(span("\n", Style::Body));
        }
        match entry {
            Entry::Prompt(text) => {
                let label = if index == 0 { "TASK" } else { "PROMPT" };
                spans.push(span(format!("{label}\n"), Style::Label));
                spans.push(span(format!("{text}\n"), Style::Body));
            }
            Entry::Reply(text) => {
                spans.push(span(format!("{text}\n"), Style::Body));
            }
            Entry::Tool { name, summary } => {
                spans.push(span(format!("▸ {name}"), Style::ToolName));
                spans.push(span(format!("  {summary}\n"), Style::Detail));
            }
            Entry::Result { summary, error } => {
                let style = if *error { Style::Error } else { Style::Detail };
                let shown = if summary.is_empty() {
                    "(no output)"
                } else {
                    summary
                };
                spans.push(span(format!("   ↳ {shown}\n"), style));
            }
        }
    }
    spans
}

/// The document shown while there is nothing to read yet.
pub fn notice(text: &str) -> Vec<Span> {
    vec![span(text, Style::Notice)]
}

/// The plain text of a document (what a test sees).
#[cfg(test)]
pub fn plain_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_prompt_is_the_task_and_results_hang_under_their_call() {
        let entries = vec![
            Entry::Prompt("Scan the repo".into()),
            Entry::Reply("Listing files.".into()),
            Entry::Tool {
                name: "Bash".into(),
                summary: "ls".into(),
            },
            Entry::Result {
                summary: "a b".into(),
                error: false,
            },
        ];
        let text = plain_text(&render(&entries));
        assert!(text.starts_with("TASK\nScan the repo\n"), "{text}");
        assert!(text.contains("▸ Bash  ls\n"), "{text}");
        assert!(text.contains("   ↳ a b\n"), "{text}");
    }

    #[test]
    fn a_failed_result_has_its_own_style_and_an_empty_one_says_so() {
        let spans = render(&[
            Entry::Result {
                summary: "no such file".into(),
                error: true,
            },
            Entry::Result {
                summary: String::new(),
                error: false,
            },
        ]);
        assert!(
            spans
                .iter()
                .any(|s| s.style == Style::Error && s.text.contains("no such file"))
        );
        assert!(plain_text(&spans).contains("(no output)"));
    }

    #[test]
    fn a_later_prompt_is_labelled_prompt_not_task() {
        let text = plain_text(&render(&[
            Entry::Prompt("first".into()),
            Entry::Prompt("second".into()),
        ]));
        assert!(text.contains("PROMPT\nsecond"), "{text}");
    }

    #[test]
    fn nothing_to_show_is_a_notice() {
        assert_eq!(plain_text(&notice("Waiting")), "Waiting");
        assert_eq!(render(&[]), Vec::new());
    }
}
