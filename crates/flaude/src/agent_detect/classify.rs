//! Pure classification of a process as a known agent CLI (SPEC §3.10.2).
//!
//! The input is what the OS reports for a tab's foreground process ([`super::process`]):
//! the resolved executable path, the executable path as invoked, and argv. Matching is
//! case-insensitive and exact on path components, and never looks at plain arguments, so
//! `vim claude.md`, `less claude.md` and `grep claude` are not Claude Code.

use flaude_proto::AgentKind;

/// Package path components that identify an interpreter-launched agent.
const PACKAGE_MARKERS: &[(&[&str], AgentKind)] = &[
    (&["@anthropic-ai", "claude-code"], AgentKind::Claude),
    (&["claude-code"], AgentKind::Claude),
    (&["@openai", "codex"], AgentKind::Codex),
    (&["@google", "gemini-cli"], AgentKind::Gemini),
    (&["gemini-cli"], AgentKind::Gemini),
];

/// Directories of native installs whose binary is not named after the agent: the Claude
/// Code native install runs a version-numbered binary such as `.../versions/2.1.330`.
const INSTALL_DIRS: &[(&str, AgentKind)] = &[
    ("/claude/versions/", AgentKind::Claude),
    ("/.local/share/claude/", AgentKind::Claude),
    ("/.claude/local/", AgentKind::Claude),
];

/// The agent a command name stands for, by exact (lowercase) name.
fn named(name: &str) -> Option<AgentKind> {
    match name {
        "claude" => Some(AgentKind::Claude),
        "codex" => Some(AgentKind::Codex),
        "gemini" => Some(AgentKind::Gemini),
        "opencode" => Some(AgentKind::OpenCode),
        "aider" => Some(AgentKind::Aider),
        "amp" => Some(AgentKind::Amp),
        "prime-agent" => Some(AgentKind::PrimeAgent),
        _ => None,
    }
}

/// The last path component of a lowercase path.
fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(slash) => &trimmed[slash + 1..],
        None => trimmed,
    }
}

/// Whether `path` contains `names` as consecutive path components.
fn has_components(path: &str, names: &[&str]) -> bool {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    parts.windows(names.len()).any(|window| window == names)
}

/// Interpreters that run agents from a script: the usual script runtimes, and the shells
/// (`#!/bin/sh` is how a wrapper or a fake agent is launched; macOS reports `/bin/bash` for it).
fn is_interpreter(name: &str) -> bool {
    matches!(
        name,
        "node" | "bun" | "deno" | "ruby" | "sh" | "bash" | "zsh" | "dash" | "ksh"
    ) || name
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("python"))
}

/// The agent an interpreter-launched script names (SPEC §3.10.2): the script's own basename,
/// or a package path it lives under.
fn script_kind(argv: &[String]) -> Option<AgentKind> {
    let script = argv.iter().skip(1).find(|arg| !arg.starts_with('-'))?;
    if let Some(kind) = named(basename(&script.to_ascii_lowercase())) {
        return Some(kind);
    }
    let script = script.to_ascii_lowercase();
    PACKAGE_MARKERS
        .iter()
        .find(|(names, _)| has_components(&script, names))
        .map(|(_, kind)| *kind)
}

/// Classify a process by its executable path (resolved), the executable path as invoked and
/// its argv (SPEC §3.10.2). `None` when it is not a known agent.
pub fn classify(exe_path: &str, invoked_path: &str, argv: &[String]) -> Option<AgentKind> {
    let exe = exe_path.to_ascii_lowercase();
    let invoked = invoked_path.to_ascii_lowercase();
    // The executable, by the name it was invoked with or by its own file name.
    if let Some(kind) = named(basename(&invoked)) {
        return Some(kind);
    }
    let argv0 = argv.first().map(String::as_str).unwrap_or_default();
    if let Some(kind) = named(&basename(argv0).to_ascii_lowercase()) {
        return Some(kind);
    }
    if let Some(kind) = named(basename(&exe)) {
        return Some(kind);
    }
    // Native installs whose binary carries a version number instead of the agent's name.
    let install = INSTALL_DIRS
        .iter()
        .find(|(dir, _)| exe.contains(dir) || invoked.contains(dir));
    if let Some((_, kind)) = install {
        return Some(*kind);
    }
    // Interpreter-launched agents: node, bun, deno, python*, ruby.
    if !is_interpreter(basename(&exe)) {
        return None;
    }
    script_kind(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    fn kind(exe: &str, invoked: &str, words: &[&str]) -> Option<AgentKind> {
        classify(exe, invoked, &argv(words))
    }

    #[test]
    fn native_claude_code_is_detected_by_all_three_of_its_names() {
        // The real shape on the developer's machine (SPEC §3.10.2 ground truth): the
        // resolved binary is version-numbered, the invoked path is the user's symlink and
        // argv[0] is the bare word.
        let exe = "/Users/u/.local/share/claude/versions/2.1.330";
        let invoked = "/Users/u/.local/bin/claude";
        assert_eq!(kind(exe, invoked, &["claude"]), Some(AgentKind::Claude));
        // started by its versioned file name: only the install directory names it
        assert_eq!(
            kind(exe, exe, &["2.1.330", "--resume"]),
            Some(AgentKind::Claude)
        );
        // other native install locations
        assert_eq!(
            kind(
                "/Users/u/.local/share/claude/2.1.3",
                "/Users/u/.local/share/claude/2.1.3",
                &["2.1.3"]
            ),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            kind("/Users/u/.claude/local/claude", "claude", &["claude"]),
            Some(AgentKind::Claude)
        );
    }

    #[test]
    fn codex_native_binary_is_detected() {
        let exe = "/opt/homebrew/Caskroom/codex/0.154.0/bin/codex";
        assert_eq!(
            kind(exe, "/opt/homebrew/bin/codex", &["codex"]),
            Some(AgentKind::Codex)
        );
        assert_eq!(
            kind("/usr/local/bin/codex", "codex", &["codex", "exec", "ls"]),
            Some(AgentKind::Codex)
        );
    }

    #[test]
    fn interpreter_launched_npm_installs_are_detected() {
        // `claude` from npm: `#!/usr/bin/env node` symlink to @anthropic-ai/claude-code/cli.js
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "/usr/local/bin/node",
                &["node", "/usr/local/bin/claude"]
            ),
            Some(AgentKind::Claude)
        );
        // run by its package path
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "/usr/local/bin/node",
                &[
                    "node",
                    "/usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js"
                ]
            ),
            Some(AgentKind::Claude)
        );
        // bare package directory
        assert_eq!(
            kind(
                "/usr/bin/node",
                "node",
                &[
                    "node",
                    "--inspect",
                    "/opt/lib/node_modules/claude-code/cli.js"
                ]
            ),
            Some(AgentKind::Claude)
        );
        // Codex from npm
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "node",
                &[
                    "node",
                    "/usr/local/lib/node_modules/@openai/codex/bin/codex.js"
                ]
            ),
            Some(AgentKind::Codex)
        );
        // bun-compiled package
        assert_eq!(
            kind(
                "/Users/u/.bun/bin/bun",
                "bun",
                &["bun", "/x/@openai/codex/bin/codex.js"]
            ),
            Some(AgentKind::Codex)
        );
    }

    #[test]
    fn gemini_shebang_script_is_detected_by_its_script_name() {
        // gemini-cli on Homebrew: `#!/opt/homebrew/opt/node/bin/node` script behind a symlink
        let exe = "/opt/homebrew/Cellar/node/25.0.0/bin/node";
        let node = "/opt/homebrew/opt/node/bin/node";
        assert_eq!(
            kind(exe, node, &[node, "/opt/homebrew/bin/gemini"]),
            Some(AgentKind::Gemini)
        );
        assert_eq!(
            kind(
                exe,
                node,
                &[node, "/opt/homebrew/Cellar/gemini-cli/0.40.1/bin/gemini"]
            ),
            Some(AgentKind::Gemini)
        );
        // a `-m` module is read like a script path: the package name alone is the marker
        assert_eq!(
            kind(
                "/usr/bin/python3",
                "python3",
                &["python3", "-m", "gemini-cli"]
            ),
            Some(AgentKind::Gemini)
        );
        // interpreter flags before the script are skipped
        assert_eq!(
            kind(
                exe,
                node,
                &[node, "--no-warnings", "/opt/homebrew/bin/gemini"]
            ),
            Some(AgentKind::Gemini)
        );
    }

    #[test]
    fn shell_scripts_and_wrappers_naming_an_agent_are_detected() {
        // A `#!/bin/sh` script called `claude`: the kernel runs `/bin/sh <script>`, and macOS
        // reports `/bin/bash` as the resolved executable behind the `/bin/sh` symlink.
        assert_eq!(
            kind("/bin/bash", "/bin/sh", &["/bin/sh", "/tmp/fake/claude"]),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            kind("/bin/zsh", "/bin/zsh", &["/bin/zsh", "/tmp/fake/codex"]),
            Some(AgentKind::Codex)
        );
        // an interactive shell started with a command (`FLAUDE_DEBUG_CMD="zsh -ic claude"`)
        assert_eq!(
            kind("/bin/zsh", "zsh", &["zsh", "-ic", "claude"]),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            kind("/bin/zsh", "zsh", &["zsh", "-il"]),
            None,
            "a login shell alone"
        );
        // a wrapper that does not exec: the shell stays in front
        assert_eq!(
            kind("/bin/bash", "bash", &["bash", "-c", "claude"]),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            kind("/bin/bash", "bash", &["bash", "-c", "make claude"]),
            None
        );
        assert_eq!(
            kind("/bin/bash", "bash", &["bash", "-c", "grep claude notes.md"]),
            None
        );
        assert_eq!(
            kind(
                "/bin/zsh",
                "zsh",
                &["zsh", "-ic", "vim /tmp/fake/claude.md"]
            ),
            None
        );
    }

    #[test]
    fn every_known_agent_has_its_own_kind() {
        assert_eq!(
            kind(
                "/opt/homebrew/Cellar/opencode/1.18.27/bin/opencode",
                "opencode",
                &["opencode"]
            ),
            Some(AgentKind::OpenCode)
        );
        assert_eq!(
            kind("/usr/local/bin/aider", "aider", &["aider", "--model", "x"]),
            Some(AgentKind::Aider)
        );
        assert_eq!(
            kind("/usr/local/bin/amp", "amp", &["amp"]),
            Some(AgentKind::Amp)
        );
        assert_eq!(
            kind(
                "/Users/someone/.local/bin/prime-agent",
                "prime-agent",
                &["prime-agent", "-p"]
            ),
            Some(AgentKind::PrimeAgent)
        );
        assert_eq!(
            kind("/usr/local/bin/gemini", "gemini", &["gemini"]),
            Some(AgentKind::Gemini)
        );
    }

    #[test]
    fn gemini_package_markers_name_gemini() {
        // the two package shapes of the npm install both carry the kind
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "node",
                &["node", "/p/@google/gemini-cli/gemini.js"]
            ),
            Some(AgentKind::Gemini)
        );
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "node",
                &["node", "/p/gemini-cli/gemini.js"]
            ),
            Some(AgentKind::Gemini)
        );
        // a similarly named package is not the marker
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "node",
                &["node", "/p/gemini-cli-tools/x.js"]
            ),
            None
        );
    }

    #[test]
    fn matching_ignores_case() {
        assert_eq!(
            kind(
                "/Users/U/Local/share/Claude/versions/2.1.330",
                "/Users/U/.local/bin/CLAUDE",
                &["Claude"]
            ),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            kind(
                "/usr/local/bin/NODE",
                "node",
                &["node", "/x/@Anthropic-ai/Claude-Code/cli.js"]
            ),
            Some(AgentKind::Claude)
        );
    }

    #[test]
    fn agents_named_as_arguments_are_not_agents() {
        assert_eq!(kind("/usr/bin/vim", "vim", &["vim", "claude.md"]), None);
        assert_eq!(kind("/usr/bin/less", "less", &["less", "claude.md"]), None);
        assert_eq!(
            kind("/usr/bin/grep", "grep", &["grep", "claude", "-r", "src"]),
            None
        );
        assert_eq!(kind("/bin/ls", "ls", &["ls", "codex"]), None);
        assert_eq!(
            kind("/usr/bin/tail", "tail", &["tail", "-f", "/tmp/claude.log"]),
            None
        );
    }

    #[test]
    fn names_must_match_exactly() {
        assert_eq!(
            kind(
                "/usr/local/bin/claude-notes",
                "claude-notes",
                &["claude-notes"]
            ),
            None
        );
        assert_eq!(
            kind("/usr/local/bin/claudette", "claudette", &["claudette"]),
            None
        );
        assert_eq!(
            kind(
                "/usr/local/bin/claude-code",
                "claude-code",
                &["claude-code"]
            ),
            None
        );
        assert_eq!(
            kind(
                "/usr/local/bin/codex-proxy",
                "codex-proxy",
                &["codex-proxy"]
            ),
            None
        );
        assert_eq!(
            kind("/usr/local/bin/myclaude", "myclaude", &["myclaude"]),
            None
        );
    }

    #[test]
    fn shells_build_tools_and_interpreters_without_an_agent_script_are_not_agents() {
        assert_eq!(kind("/bin/zsh", "/bin/zsh", &["/bin/zsh", "-il"]), None);
        assert_eq!(
            kind("/bin/bash", "bash", &["bash", "-c", "claude --help"]),
            None
        );
        assert_eq!(kind("/usr/bin/make", "make", &["make", "claude"]), None);
        // the interpreter's own flags and code are not a script
        assert_eq!(
            kind(
                "/usr/bin/python3",
                "python3",
                &["python3", "-c", "import claude"]
            ),
            None
        );
        assert_eq!(
            kind(
                "/Users/u/.prime/agent/kernel-venv/bin/python",
                "python",
                &[
                    "/Users/u/.prime/agent/kernel-venv/bin/python",
                    "-P",
                    "-s",
                    "-m",
                    "rlm.repl"
                ]
            ),
            None
        );
        assert_eq!(
            kind("/usr/local/bin/node", "node", &["node", "--version"]),
            None
        );
        assert_eq!(
            kind(
                "/usr/local/bin/deno",
                "deno",
                &["deno", "run", "npm:@google/gemini-cli"]
            ),
            None
        );
    }

    #[test]
    fn directories_that_merely_contain_the_word_claude_do_not_match() {
        assert_eq!(
            kind("/Users/u/code/claude/bin/tool", "tool", &["tool"]),
            None,
            "only the whole `/claude/versions/` directory names the install"
        );
        assert_eq!(kind("/Users/u/code/claude-versions/x", "x", &["x"]), None);
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "node",
                &["node", "/Users/u/code/claude-code-tools/dev.js"]
            ),
            None
        );
        assert_eq!(
            kind(
                "/usr/local/bin/node",
                "node",
                &["node", "/Users/u/code/codex/dev.js"]
            ),
            None
        );
    }

    #[test]
    fn package_markers_need_whole_path_components() {
        assert_eq!(
            kind(
                "/usr/bin/node",
                "node",
                &["node", "/p/@openai/codex/bin/codex.js"]
            ),
            Some(AgentKind::Codex)
        );
        assert_eq!(
            kind(
                "/usr/bin/node",
                "node",
                &["node", "/p/@openai/codex-tools/x.js"]
            ),
            None
        );
        assert_eq!(
            kind(
                "/usr/bin/node",
                "node",
                &["node", "/p/@google/gemini-cli/gemini.js"]
            ),
            Some(AgentKind::Gemini)
        );
    }

    #[test]
    fn empty_inputs_are_not_agents() {
        assert_eq!(classify("", "", &[]), None);
        assert_eq!(kind("", "", &[""]), None);
    }
}
