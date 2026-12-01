//! The shell environment of a spawned tab (SPEC §3.9.5): pure construction, so the
//! variables a new shell sees are decided in one tested place.

use crate::tabs::TabId;

/// The provisional title of a tab started with `--run` (SPEC §3.9.5): the first word of
/// the command, its basename, capped at 24 characters, shown until a real title arrives.
/// An explicit `--title` always wins.
pub fn run_title(run: &str) -> String {
    let word = run.split_whitespace().next().unwrap_or_default();
    let base = std::path::Path::new(word)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let base = if base.is_empty() { word } else { &base };
    base.chars().take(24).collect()
}

/// `FLAUDE_PARENT_TAB_ID=<parent>` for a spawned tab's shell; empty for a top-level tab.
pub fn parent_env(parent: Option<TabId>) -> Vec<(String, String)> {
    parent
        .map(|id| ("FLAUDE_PARENT_TAB_ID".to_string(), id.to_string()))
        .into_iter()
        .collect()
}

/// The environment of a new tab's shell (SPEC §7.2.1, §7.5.1, §3.9.5): Flaude's own
/// variables, then `FLAUDE_PARENT_TAB_ID` when the tab was spawned, then the agent
/// variables (`FLAUDE_SOCKET`, `FLAUDE_CTL`, `PATH`).
pub fn shell_env(
    id: TabId,
    parent: Option<TabId>,
    agent: &[(String, String)],
) -> Vec<(String, String)> {
    let mut env = vec![
        ("FLAUDE".to_string(), "1".to_string()),
        ("FLAUDE_TAB_ID".to_string(), id.to_string()),
    ];
    env.extend(parent_env(parent));
    env.extend(agent.iter().cloned());
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: u128) -> TabId {
        TabId(uuid::Uuid::from_u128(value))
    }

    fn pairs(env: &[(String, String)]) -> Vec<(&str, &str)> {
        env.iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    #[test]
    fn run_titles_name_the_command_not_its_arguments() {
        assert_eq!(run_title("npm run dev"), "npm");
        assert_eq!(run_title("/usr/bin/python3 -V"), "python3");
        assert_eq!(run_title("claude --model sonnet"), "claude");
        assert_eq!(run_title("   "), "");
    }

    #[test]
    fn run_titles_are_capped() {
        let long = "a".repeat(40);
        assert_eq!(run_title(&long).chars().count(), 24);
    }

    #[test]
    fn a_top_level_tab_gets_no_parent_variable() {
        let env = shell_env(id(1), None, &[]);
        assert_eq!(
            pairs(&env),
            [
                ("FLAUDE", "1"),
                ("FLAUDE_TAB_ID", "00000000-0000-0000-0000-000000000001")
            ]
        );
        assert!(parent_env(None).is_empty());
    }

    #[test]
    fn a_spawned_tab_gets_its_parent_id() {
        let parent = id(2);
        let env = shell_env(
            id(1),
            Some(parent),
            &[("FLAUDE_SOCKET".into(), "/tmp/s".into())],
        );
        assert_eq!(
            pairs(&env),
            [
                ("FLAUDE", "1"),
                ("FLAUDE_TAB_ID", "00000000-0000-0000-0000-000000000001"),
                (
                    "FLAUDE_PARENT_TAB_ID",
                    "00000000-0000-0000-0000-000000000002"
                ),
                ("FLAUDE_SOCKET", "/tmp/s"),
            ]
        );
    }
}
