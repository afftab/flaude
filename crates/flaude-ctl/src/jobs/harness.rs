//! The harness table and job limits (SPEC §3.19.2, §3.19.5), read from the app's
//! `config.toml` — `[workers] name = "<template>"` and `[jobs] max_running`. The file is
//! located the same way `crates/flaude` locates it, without depending on the app crate.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Jobs allowed to run at once when the config says nothing (SPEC §3.19.5).
pub const DEFAULT_MAX_RUNNING: u32 = 5;

/// The parsed `[workers]` and `[jobs]` tables; anything missing or malformed keeps the
/// defaults, like the app's own config loader.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessTable {
    /// Harness name -> shell command template with a `{prompt}` placeholder.
    pub workers: BTreeMap<String, String>,
    /// At most this many jobs run at once (SPEC §3.19.5).
    pub max_running: u32,
}

impl Default for HarnessTable {
    fn default() -> Self {
        HarnessTable {
            workers: BTreeMap::new(),
            max_running: DEFAULT_MAX_RUNNING,
        }
    }
}

impl HarnessTable {
    /// The template of `name`, or `None` for a harness the table does not know: `spawn`
    /// accepts only names in the table, so an orchestrator can never supply a command
    /// (SPEC §3.19.2).
    pub fn template(&self, name: &str) -> Option<&str> {
        self.workers.get(name).map(|template| template.as_str())
    }
}

/// The config file path, the same rule the app uses: `$FLAUDE_CONFIG`, else
/// `~/.config/flaude/config.toml`. `None` without `HOME`; the callers then run on defaults.
pub fn config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("FLAUDE_CONFIG").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(Path::new(&home).join(".config/flaude/config.toml"))
}

/// Read the harness table from `path`. A missing or unreadable file is the default table;
/// a syntax error costs the whole file, a bad key only its own value.
pub fn load(path: Option<&Path>) -> HarnessTable {
    let Some(path) = path else {
        return HarnessTable::default();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return HarnessTable::default();
    };
    parse(&text).unwrap_or_default()
}

/// Parse the two tables out of a config file. The `toml` crate is already in the workspace,
/// so the tables are read from a parsed value: one malformed key must not hide the others.
pub fn parse(text: &str) -> Option<HarnessTable> {
    let value: toml::Value = toml::from_str(text).ok()?;
    let mut table = HarnessTable::default();
    if let Some(workers) = value.get("workers").and_then(|v| v.as_table()) {
        for (name, template) in workers {
            if let Some(template) = template.as_str() {
                table.workers.insert(name.clone(), template.to_string());
            }
        }
    }
    if let Some(limit) = value
        .get("jobs")
        .and_then(|jobs| jobs.get("max_running"))
        .and_then(|limit| limit.as_integer())
        .filter(|limit| *limit >= 0)
    {
        table.max_running = limit as u32;
    }
    Some(table)
}

/// The shell command for a harness template (SPEC §3.19.2): `{prompt}` becomes
/// `"$FLAUDE_TASK"`, an environment variable, so the task text is never parsed by the shell.
pub fn build_command(template: &str) -> String {
    template.replace("{prompt}", "\"$FLAUDE_TASK\"")
}

/// The environment a harness runs with: the task text and where it came from.
pub fn harness_env(task: &str, task_path: &Path) -> Vec<(String, String)> {
    vec![
        ("FLAUDE_TASK".to_string(), task.to_string()),
        (
            "FLAUDE_TASK_FILE".to_string(),
            task_path.display().to_string(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_the_default_table() {
        assert_eq!(load(None), HarnessTable::default());
        assert_eq!(
            load(Some(Path::new("/nonexistent/config.toml"))),
            HarnessTable::default()
        );
        assert_eq!(HarnessTable::default().max_running, 5);
    }

    #[test]
    fn both_tables_are_read() {
        let text = "[workers]\nopencode = \"opencode run {prompt}\"\n\n[jobs]\nmax_running = 2\n";
        let table = parse(text).unwrap();
        assert_eq!(table.template("opencode"), Some("opencode run {prompt}"));
        assert_eq!(table.max_running, 2);
    }

    #[test]
    fn the_cap_defaults_when_the_config_says_nothing() {
        let table = parse("[workers]\nx = \"y\"\n").unwrap();
        assert_eq!(table.max_running, DEFAULT_MAX_RUNNING);
    }

    #[test]
    fn a_bad_value_costs_only_itself() {
        let text = "[workers]\nx = \"y\"\n[jobs]\nmax_running = -3\n";
        let table = parse(text).unwrap();
        assert_eq!(table.template("x"), Some("y"));
        assert_eq!(table.max_running, DEFAULT_MAX_RUNNING);
    }

    #[test]
    fn non_string_templates_are_ignored() {
        let table = parse("[workers]\nbad = 3\ngood = \"echo hi\"\n").unwrap();
        assert_eq!(table.workers.len(), 1);
        assert_eq!(table.template("good"), Some("echo hi"));
    }

    #[test]
    fn a_syntax_error_is_the_default_table() {
        assert_eq!(parse("not toml ["), None);
        assert_eq!(parse(""), Some(HarnessTable::default()));
    }

    #[test]
    fn the_prompt_becomes_the_task_variable() {
        assert_eq!(
            build_command("opencode run {prompt}"),
            "opencode run \"$FLAUDE_TASK\""
        );
        assert_eq!(build_command("plain"), "plain");
    }

    #[test]
    fn a_template_with_no_placeholder_still_gets_the_env() {
        let env = harness_env("do things", Path::new("/jobs/1/task.md"));
        assert_eq!(env[0].0, "FLAUDE_TASK");
        assert_eq!(env[0].1, "do things");
        assert_eq!(env[1].0, "FLAUDE_TASK_FILE");
        assert_eq!(env[1].1, "/jobs/1/task.md");
    }
}
