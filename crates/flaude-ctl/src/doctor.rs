//! `flaude-ctl doctor`: why does a tab not show agent activity or sub-agent rows? Every link
//! of the chain is checked and the first broken one is named: the tab environment, the
//! control socket, the hooks in Claude Code's settings, and a live test event. The decisions
//! here are pure (settings JSON and environment values in, findings out); `main.rs` does the
//! reading and the socket calls.

use crate::install;
use serde_json::Value;

/// One line of the report.
#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub ok: bool,
    pub text: String,
}

impl Finding {
    pub fn good(text: impl Into<String>) -> Finding {
        Finding {
            ok: true,
            text: text.into(),
        }
    }

    pub fn bad(text: impl Into<String>) -> Finding {
        Finding {
            ok: false,
            text: text.into(),
        }
    }
}

/// The environment Flaude gives every tab (SPEC §7.5.1), as the values this process sees.
pub struct TabEnv<'a> {
    pub tab_id: Option<&'a str>,
    pub socket: Option<&'a str>,
    pub ctl: Option<&'a str>,
    /// Whether the `ctl` path names an executable file.
    pub ctl_is_executable: bool,
}

/// Findings about the tab environment. Hooks only run for a tab that has all three values:
/// the installed command is `[ -n "$FLAUDE_CTL" ] && ... || true`, which does nothing without them.
pub fn env_findings(env: &TabEnv) -> Vec<Finding> {
    let mut findings = Vec::new();
    match env.tab_id {
        Some(id) => findings.push(Finding::good(format!("this shell is a Flaude tab ({id})"))),
        None => findings.push(Finding::bad(
            "FLAUDE_TAB_ID is not set: run `flaude-ctl doctor` inside a Flaude tab (hooks fired from any other terminal are ignored)",
        )),
    }
    if env.socket.is_none() {
        findings.push(Finding::bad("FLAUDE_SOCKET is not set"));
    }
    match env.ctl {
        None => findings.push(Finding::bad(
            "FLAUDE_CTL is not set, so the installed hook command silently does nothing",
        )),
        Some(path) if !env.ctl_is_executable => findings.push(Finding::bad(format!(
            "FLAUDE_CTL points at {path}, which is not an executable file (the app was moved or removed: reinstall the hooks)"
        ))),
        Some(path) => findings.push(Finding::good(format!("hook command resolves ({path})"))),
    }
    findings
}

/// Findings about Claude Code's settings file.
pub fn settings_findings(settings: &Result<Value, String>, path: &str) -> Vec<Finding> {
    let root = match settings {
        Ok(root) => root,
        Err(error) => {
            return vec![Finding::bad(format!(
                "{path}: {error} (install the hooks with `flaude-ctl install-hooks claude`)"
            ))];
        }
    };
    let mut findings = Vec::new();
    if root.get("disableAllHooks") == Some(&Value::Bool(true)) {
        findings.push(Finding::bad(format!(
            "{path} sets disableAllHooks: Claude Code runs no hooks at all"
        )));
    }
    findings.push(installed_finding(root, path));
    findings
}

fn installed_finding(root: &Value, path: &str) -> Finding {
    let installed = install::installed_events(root);
    let missing: Vec<&str> = install::Agent::Claude
        .events()
        .iter()
        .copied()
        .filter(|event| !installed.contains(event))
        .collect();
    if missing.is_empty() {
        return Finding::good(format!(
            "{path}: all {} Flaude hooks are installed",
            installed.len()
        ));
    }
    let subagents = missing
        .iter()
        .any(|event| *event == "SubagentStart" || *event == "SubagentStop");
    let hint = if subagents {
        " Sub-agent rows need SubagentStart and SubagentStop."
    } else {
        ""
    };
    Finding::bad(format!(
        "{path}: missing hooks: {}.{hint} Run `flaude-ctl install-hooks claude --dry-run`, then without --dry-run, then start a NEW Claude session (a running one keeps the hooks it started with)",
        missing.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn complete_settings() -> Value {
        let mut root = json!({});
        install::merge(&mut root, install::Agent::Claude).unwrap();
        root
    }

    #[test]
    fn a_complete_install_is_all_good() {
        let findings = settings_findings(&Ok(complete_settings()), "settings.json");
        assert!(findings.iter().all(|finding| finding.ok), "{findings:?}");
    }

    #[test]
    fn missing_subagent_hooks_are_named_with_their_consequence() {
        let mut root = complete_settings();
        let hooks = root["hooks"].as_object_mut().unwrap();
        hooks.remove("SubagentStart");
        hooks.remove("SubagentStop");
        let findings = settings_findings(&Ok(root), "settings.json");
        let bad: Vec<&Finding> = findings.iter().filter(|finding| !finding.ok).collect();
        assert_eq!(bad.len(), 1);
        assert!(
            bad[0].text.contains("SubagentStart, SubagentStop"),
            "{}",
            bad[0].text
        );
        assert!(
            bad[0].text.contains("Sub-agent rows need"),
            "{}",
            bad[0].text
        );
    }

    #[test]
    fn a_user_hook_that_only_mentions_the_variable_is_not_ours() {
        let root = json!({"hooks": {"Stop": [{"hooks": [{"type": "command",
            "command": "echo $FLAUDE_CTL"}]}]}});
        let findings = settings_findings(&Ok(root), "settings.json");
        assert!(
            findings
                .iter()
                .any(|finding| !finding.ok && finding.text.contains("Stop"))
        );
    }

    #[test]
    fn disable_all_hooks_is_reported() {
        let mut root = complete_settings();
        root["disableAllHooks"] = json!(true);
        let findings = settings_findings(&Ok(root), "settings.json");
        assert!(
            findings
                .iter()
                .any(|finding| !finding.ok && finding.text.contains("disableAllHooks"))
        );
    }

    #[test]
    fn an_unreadable_settings_file_points_at_the_installer() {
        let findings = settings_findings(&Err("No such file".into()), "~/.claude/settings.json");
        assert_eq!(findings.len(), 1);
        assert!(!findings[0].ok);
        assert!(findings[0].text.contains("install-hooks"));
    }

    #[test]
    fn a_missing_tab_environment_is_named_value_by_value() {
        let env = TabEnv {
            tab_id: None,
            socket: None,
            ctl: None,
            ctl_is_executable: false,
        };
        let findings = env_findings(&env);
        assert_eq!(findings.iter().filter(|finding| !finding.ok).count(), 3);
        let healthy = TabEnv {
            tab_id: Some("t1"),
            socket: Some("/tmp/s"),
            ctl: Some("/Applications/Flaude.app/Contents/MacOS/flaude-ctl"),
            ctl_is_executable: true,
        };
        assert!(env_findings(&healthy).iter().all(|finding| finding.ok));
    }

    #[test]
    fn a_moved_app_is_reported_through_the_ctl_path() {
        let env = TabEnv {
            tab_id: Some("t1"),
            socket: Some("/tmp/s"),
            ctl: Some("/old/place/flaude-ctl"),
            ctl_is_executable: false,
        };
        let findings = env_findings(&env);
        assert!(
            findings
                .iter()
                .any(|finding| !finding.ok && finding.text.contains("moved"))
        );
    }
}
