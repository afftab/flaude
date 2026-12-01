//! Validation of the `tab.new` input (SPEC §3.9.5), shared by the CLI and the app: the CLI
//! refuses or cleans up bad input before it contacts the app, and the app checks again because
//! the socket is untrusted input.

/// Longest `--run` command accepted, in bytes.
pub const MAX_RUN_BYTES: usize = 4 * 1024;
/// Longest tab title kept (`--title`, `tab.rename`), in characters.
pub const MAX_TITLE_CHARS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    #[error("--run is {size} bytes; the limit is {MAX_RUN_BYTES}")]
    TooLong { size: usize },
    #[error("--run contains a control character (U+{code:04X}); none are allowed, tab included")]
    Control { code: u32 },
}

/// Check a `--run` command: at most [`MAX_RUN_BYTES`] bytes and no control character at all.
/// The command is typed into the new tab's shell, so a newline would submit a second command,
/// and a tab triggers shell completion mid-line, changing the command Enter runs. Rejecting
/// every control character keeps exactly the typed command per `--run`.
pub fn validate_run(command: &str) -> Result<(), RunError> {
    if command.len() > MAX_RUN_BYTES {
        return Err(RunError::TooLong {
            size: command.len(),
        });
    }
    for character in command.chars() {
        if character.is_control() {
            return Err(RunError::Control {
                code: character as u32,
            });
        }
    }
    Ok(())
}

/// Clean a tab title (`--title`, `tab.rename`): drop control characters (a newline or escape
/// sequence must not reach the sidebar or a title report), then keep at most
/// [`MAX_TITLE_CHARS`] characters. The cap counts characters, so a multi-byte character is
/// never split.
pub fn clean_title(raw: &str) -> String {
    raw.chars()
        .filter(|character| !character.is_control())
        .take(MAX_TITLE_CHARS)
        .collect()
}

/// The surface `initial_input` for a `--run` command: the command and a newline, so the shell
/// runs it as if the user typed it and pressed return (SPEC §3.9.5).
pub fn initial_input(command: &str) -> String {
    format!("{command}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_a_normal_command() {
        assert_eq!(validate_run("echo hi; sleep 30"), Ok(()));
        assert_eq!(validate_run(""), Ok(()));
        // the two characters backslash and t, not a tab
        assert_eq!(validate_run(r"printf 'a\tb'"), Ok(()));
    }

    #[test]
    fn refuses_every_control_character_including_tab() {
        for bad in ["echo\nhi", "echo\rhi", "echo\0", "echo\x1bhi", "echo\u{7f}"] {
            let error = validate_run(bad).unwrap_err();
            assert!(matches!(error, RunError::Control { .. }), "{bad:?}");
        }
        // a tab would complete mid-line in the shell and change what Enter runs
        assert_eq!(
            validate_run("git\tco"),
            Err(RunError::Control { code: 0x09 })
        );
        assert!(validate_run("printf 'a\tb'").is_err());
        // the refusal names the character
        let message = validate_run("git\tco").unwrap_err().to_string();
        assert!(
            message.contains("U+0009") && message.contains("tab"),
            "{message}"
        );
    }

    #[test]
    fn title_is_cleaned_and_capped_on_a_char_boundary() {
        assert_eq!(
            clean_title("Refactor\n auth\tmiddleware"),
            "Refactor authmiddleware"
        );
        assert_eq!(clean_title("a\u{0}b\u{7f}c\u{1b}[0m"), "abc[0m");
        assert_eq!(clean_title("\u{0}\n"), "");
        assert_eq!(clean_title(""), "");
        let long = "x".repeat(MAX_TITLE_CHARS + 10);
        assert_eq!(clean_title(&long), "x".repeat(MAX_TITLE_CHARS));
        // the cap counts characters and never splits a multi-byte one
        let multibyte = "ä".repeat(MAX_TITLE_CHARS + 5);
        let cleaned = clean_title(&multibyte);
        assert_eq!(cleaned.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(cleaned.len(), MAX_TITLE_CHARS * 2);
        // control characters are dropped before the cap, so they do not eat into the budget
        let mixed = format!("{}\n{}", "a".repeat(200), "b".repeat(100));
        assert_eq!(clean_title(&mixed).chars().count(), MAX_TITLE_CHARS);
        assert_eq!(
            clean_title(&mixed),
            format!("{}{}", "a".repeat(200), "b".repeat(56))
        );
    }

    #[test]
    fn refuses_more_than_four_kibibytes() {
        let ok = "x".repeat(MAX_RUN_BYTES);
        assert_eq!(validate_run(&ok), Ok(()));
        let too_long = "x".repeat(MAX_RUN_BYTES + 1);
        assert_eq!(
            validate_run(&too_long),
            Err(RunError::TooLong {
                size: MAX_RUN_BYTES + 1
            })
        );
        // the limit is in bytes, not characters
        let multibyte = "é".repeat(MAX_RUN_BYTES / 2 + 1);
        assert!(matches!(
            validate_run(&multibyte),
            Err(RunError::TooLong { .. })
        ));
    }

    #[test]
    fn initial_input_appends_exactly_one_newline() {
        assert_eq!(initial_input("echo hi"), "echo hi\n");
        // a validated command cannot contain a newline, so nothing else is submitted
        assert!(validate_run("echo hi\nrm -rf /").is_err());
    }
}
