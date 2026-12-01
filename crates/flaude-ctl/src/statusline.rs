//! The Claude Code status-line bridge (SPEC §3.11).
//!
//! `flaude-ctl statusline [--chain-b64 <base64>]` is the command Claude Code runs as its
//! status line. It parses the start of the JSON object on stdin (size-capped, best
//! effort), sends the typed fields the app shows (`session_id`, `session_name`, model
//! display name) as one `session.info` request (fire-and-forget within [`BUDGET`]), then
//! chains: the wrapped command, when one is configured, runs with all of the same stdin,
//! however large or late, and its stdout and exit status pass through unchanged. Without a wrapped command it prints nothing; without `FLAUDE_SOCKET` /
//! `FLAUDE_TAB_ID` it only chains. It never prints anything of its own to stdout, so the
//! user's status line looks exactly as before.
//!
//! `install-statusline` / `uninstall-statusline` edit the `statusLine` slot of Claude Code's
//! `settings.json` through the same file handling as the hooks installer
//! (`install::apply_edit`). The installed command is a POSIX `if` that runs the original
//! status-line command itself when `flaude-ctl` is missing, so removing or moving the app
//! never breaks the user's own status line (SPEC §3.11.3, robustness requirement). The
//! original command stands on its own line(s) inside the `if`, so one that ends in a comment,
//! `&`, `;` or a backslash cannot swallow the closing `fi`; as a last check the generated
//! command must pass `sh -n` before anything is written.

use crate::base64;
use crate::hook::{MAX_NAME_CHARS, MAX_TITLE_CHARS, StdinStream, debug, sanitize};
use crate::install::{self, Outcome};
use flaude_proto::protocol::SessionInfoParams;
use flaude_proto::{Client, Request};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

/// Budget for the `session.info` request; the status line never waits longer.
pub const BUDGET: Duration = Duration::from_millis(300);
/// How long the bridge waits for stdin before it parses what has arrived (Claude writes the
/// JSON and closes the pipe at once); the wrapped command keeps receiving whatever comes
/// later.
pub const READ_BUDGET: Duration = Duration::from_secs(1);
/// Most stdin bytes parsed for the report; the wrapped command still gets all of stdin.
pub const MAX_STDIN: usize = 512 * 1024;
/// The settings key Claude Code reads its status line from.
const KEY: &str = "statusLine";
/// Closes the fallback of an installed bridge that wraps a command: a comment on its own
/// line, after the original command. Whatever that command's last line ended with (a
/// comment, `&`, `;`, a backslash-newline continuation), this line ends it and `fi` follows
/// on a line of its own.
const FALLBACK_END: &str = " # end of the fallback installed by Flaude";

// --- the bridge command -----------------------------------------------------------------

/// The status-line JSON fields Flaude uses, already sanitized.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct StatusFields {
    pub session_id: Option<String>,
    pub session_name: Option<String>,
    pub model: Option<String>,
}

/// Parse the status-line JSON (the "Available data" table of the official docs); tolerant
/// of anything odd. Only the three typed fields are looked at.
pub fn parse_fields(raw: &[u8], truncated: bool) -> StatusFields {
    if truncated {
        return StatusFields::default();
    }
    let Ok(value) = serde_json::from_slice::<Value>(raw) else {
        return StatusFields::default();
    };
    let model = value
        .get("model")
        .and_then(|model| model.get("display_name"))
        .and_then(Value::as_str);
    StatusFields {
        session_id: value
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        session_name: sanitize(
            value.get("session_name").and_then(Value::as_str),
            MAX_TITLE_CHARS,
        ),
        model: sanitize(model, MAX_NAME_CHARS),
    }
}

/// The one request the bridge sends: typed fields only, never the raw JSON.
pub fn request(fields: &StatusFields, tab_id: &str) -> Request {
    Request::SessionInfo(SessionInfoParams {
        tab_id: tab_id.to_owned(),
        agent: Some("claude".into()),
        session_id: fields.session_id.clone(),
        session_name: fields.session_name.clone(),
        model: fields.model.clone(),
    })
}

/// Entry point: report to the app (inside Flaude), then chain. Never fails on its own.
pub fn run(chain_b64: Option<&str>) -> ExitCode {
    let target = flaude_target();
    let wrapped = chain_b64.map(decode_command);
    if target.is_none() && wrapped.is_none() {
        // Outside Flaude with nothing to chain: there is nothing to do at all.
        return ExitCode::SUCCESS;
    }
    // Only the first MAX_STDIN bytes are parsed; the wrapped command still gets all of stdin.
    let mut stdin = StdinStream::start();
    let (raw, truncated) = stdin.take(Instant::now() + READ_BUDGET, MAX_STDIN);
    if let Some((socket, tab_id)) = &target {
        report(socket, tab_id, &raw, truncated);
    }
    match wrapped {
        Some(Some(command)) => chain(&command, stdin),
        Some(None) => {
            debug("ignoring --chain-b64: not valid base64");
            ExitCode::SUCCESS
        }
        None => ExitCode::SUCCESS,
    }
}

/// `FLAUDE_SOCKET` and `FLAUDE_TAB_ID`, when both are set: where the report goes.
fn flaude_target() -> Option<(PathBuf, String)> {
    let socket = std::env::var_os("FLAUDE_SOCKET").filter(|value| !value.is_empty())?;
    let tab_id = std::env::var_os("FLAUDE_TAB_ID").filter(|value| !value.is_empty())?;
    Some((PathBuf::from(socket), tab_id.to_string_lossy().into_owned()))
}

/// Decode the wrapped command; `None` (outer) when the argument is not valid base64 or
/// not UTF-8 text.
fn decode_command(encoded: &str) -> Option<String> {
    let bytes = base64::decode(encoded)?;
    let command = String::from_utf8(bytes).ok()?;
    Some(command)
}

/// Send one `session.info` for the stdin JSON, within [`BUDGET`]; failures are only logged
/// under `FLAUDE_DEBUG` and never reach the status line.
fn report(socket: &Path, tab_id: &str, raw: &[u8], truncated: bool) {
    let fields = parse_fields(raw, truncated);
    let sent = Client::connect(socket, BUDGET)
        .map_err(|e| e.to_string())
        .and_then(|mut client| {
            client
                .call(request(&fields, tab_id))
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
    if let Err(error) = sent {
        debug(error);
    }
}

/// Run `command` through `sh -c` with all of `stdin` on its stdin: the bytes already read
/// and the rest as it arrives, so the command sees exactly what it would without the bridge,
/// however large stdin is or however late it closes. Its stdout and stderr are inherited, so
/// the output reaches Claude Code exactly as the command produced it. Returns the command's
/// exit code (`127` when `sh` itself cannot start).
fn chain(command: &str, stdin: StdinStream) -> ExitCode {
    let spawned = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            debug(format!(
                "cannot run the wrapped status-line command: {error}"
            ));
            return ExitCode::from(127);
        }
    };
    // The wrapped command may never read stdin (or read it slowly): feed it from a thread
    // so a full pipe cannot hold up the wait below.
    if let Some(pipe) = child.stdin.take() {
        stdin.feed(pipe);
    }
    match child.wait() {
        Ok(status) => match status.code().and_then(|code| u8::try_from(code).ok()) {
            Some(code) => ExitCode::from(code),
            None => ExitCode::FAILURE,
        },
        Err(error) => {
            debug(format!(
                "cannot wait for the wrapped status-line command: {error}"
            ));
            ExitCode::FAILURE
        }
    }
}

// --- install / uninstall ----------------------------------------------------------------

/// A `statusLine` command installed by Flaude, with the user command it wraps (if any).
#[derive(Debug, PartialEq, Eq)]
struct Ours {
    chain: Option<String>,
}

/// The command Flaude installs (SPEC §3.11.3): a POSIX `if` that runs the bridge while
/// `flaude-ctl` is executable and the original command otherwise. With no original command
/// the fallback is `:`, so the line stays valid and prints nothing. The original command is
/// also carried in `--chain-b64`, so uninstall can restore it exactly.
///
/// With a command the fallback is written on its own line(s), closed by [`FALLBACK_END`]:
/// appended to one line before `; fi`, a command ending in a comment, `&`, `;` or a
/// backslash would turn the whole status line into a syntax error.
pub fn bridge_command(ctl: &str, chain: Option<&str>) -> String {
    let quoted = quote(ctl);
    let Some(chain) = chain.filter(|chain| !chain.is_empty()) else {
        return format!("if [ -x {quoted} ]; then {quoted} statusline; else :; fi");
    };
    format!(
        "if [ -x {quoted} ]; then {quoted} statusline --chain-b64 {}; else\n{chain}\n{FALLBACK_END}\nfi",
        base64::encode(chain.as_bytes())
    )
}

/// Quote `text` for a POSIX shell only if it needs it.
fn quote(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Read one single-quoted shell word at the start of `text` (`'` inside it is written
/// `'\''`), returning the word and the rest of `text`. `None` when `text` does not start
/// with a complete quoted word.
fn single_quoted(text: &str) -> Option<(String, &str)> {
    let mut rest = text.strip_prefix('\'')?;
    let mut word = String::new();
    loop {
        let end = rest.find('\'')?;
        word.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        match rest.strip_prefix("\\''") {
            Some(after) => {
                word.push('\'');
                rest = after;
            }
            None => return Some((word, rest)),
        }
    }
}

/// Whether `path` names the `flaude-ctl` binary.
fn is_ctl(path: &str) -> bool {
    path.rsplit('/').next() == Some("flaude-ctl")
}

/// One shell word at the start of `text`: a single-quoted word (quotes resolved), or
/// everything up to `end`. The returned rest starts at `end` in both cases.
fn shell_word<'a>(text: &'a str, end: &str) -> Option<(String, &'a str)> {
    if let Some((word, rest)) = single_quoted(text) {
        return Some((word, rest));
    }
    let index = text.find(end)?;
    Some((text[..index].to_string(), &text[index..]))
}

/// Recognize a command Flaude installed and recover the user command it wraps. Both the
/// current guarded form and the earlier plain `<ctl> statusline …` form are accepted, so an
/// upgrade rewrites the old one in place.
fn parse_ours(command: &str) -> Option<Ours> {
    parse_guarded(command).or_else(|| parse_plain(command))
}

/// The guarded form: `if [ -x '<ctl>' ]; then '<ctl>' statusline …; else …; fi`, with the
/// fallback on one line (the second generation) or on its own lines closed by
/// [`FALLBACK_END`] (current). Both wrap the command in the `--chain-b64` argument.
fn parse_guarded(command: &str) -> Option<Ours> {
    let rest = command.strip_prefix("if [ -x ")?;
    let (ctl, rest) = shell_word(rest, " ]; then ")?;
    let rest = rest.strip_prefix(" ]; then ")?;
    let (again, rest) = shell_word(rest, " statusline")?;
    let rest = rest.strip_prefix(" statusline")?;
    if ctl != again || !is_ctl(&ctl) {
        return None;
    }
    match rest.strip_prefix(" --chain-b64 ") {
        Some(rest) => parse_chained(rest),
        None => (rest == "; else :; fi").then_some(Ours { chain: None }),
    }
}

/// After `--chain-b64 <base64>`: `; else <command>; fi` or
/// `; else\n<command>\n<FALLBACK_END>\nfi`. The wrapped command comes from the base64
/// argument, never from the fallback text, so it is restored byte for byte.
fn parse_chained(rest: &str) -> Option<Ours> {
    let (encoded, fallback) = rest.split_once("; else")?;
    if encoded.split_whitespace().count() != 1 {
        return None;
    }
    let chain = decode_command(encoded)?;
    let one_line = |fallback: &str| fallback.starts_with(' ') && fallback.ends_with("; fi");
    let own_lines = |fallback: &str| {
        fallback.starts_with('\n') && fallback.ends_with(&format!("\n{FALLBACK_END}\nfi"))
    };
    (one_line(fallback) || own_lines(fallback)).then_some(Ours { chain: Some(chain) })
}

/// The form before the fail-safe fallback: `<ctl> statusline [--chain-b64 <base64>]`.
fn parse_plain(command: &str) -> Option<Ours> {
    let (head, chain) = match command.split_once(" statusline --chain-b64 ") {
        Some((head, encoded)) => {
            if encoded.split_whitespace().count() != 1 {
                return None;
            }
            (head, Some(decode_command(encoded)?))
        }
        None => (command.strip_suffix(" statusline")?, None),
    };
    let path = single_quoted(head)
        .filter(|(_, rest)| rest.is_empty())
        .map(|(word, _)| word)
        .unwrap_or_else(|| head.to_string());
    is_ctl(&path).then_some(Ours { chain })
}

/// Install the bridge into `root`'s `statusLine` slot (SPEC §3.11.3). Returns whether
/// anything changed.
pub fn merge(root: &mut Value, ctl: &str) -> Result<bool, String> {
    let obj = root
        .as_object_mut()
        .ok_or("top-level JSON value is not an object")?;
    let slot = obj.get_mut(KEY).filter(|slot| !slot.is_null());
    let Some(slot) = slot else {
        let command = checked_bridge_command(ctl, None)?;
        let fresh = json!({"type": "command", "command": command});
        obj.insert(KEY.into(), fresh);
        return Ok(true);
    };
    let slot = slot
        .as_object_mut()
        .ok_or_else(|| format!("{KEY} exists but is not an object"))?;
    wrap_or_refresh(slot, ctl)
}

/// [`bridge_command`] for `ctl`, refused unless `sh -n` accepts it: whatever the user's
/// command or the app's path contains, a status line the shell cannot parse is never
/// written to `settings.json`.
fn checked_bridge_command(ctl: &str, chain: Option<&str>) -> Result<String, String> {
    let command = bridge_command(ctl, chain);
    let check = Command::new("sh")
        .arg("-n")
        .arg("-c")
        .arg(&command)
        .output();
    match check {
        Ok(output) if output.status.success() => Ok(command),
        Ok(output) => Err(format!(
            "refusing to install the Flaude status-line bridge: `sh -n` rejects the \
             generated command ({})",
            first_line(&output.stderr)
        )),
        Err(error) => Err(format!(
            "refusing to install the Flaude status-line bridge: cannot check the \
             generated command with `sh -n` ({error})"
        )),
    }
}

/// The first line of `bytes`, never empty (for an error message).
fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .next()
        .unwrap_or("syntax error")
        .to_owned()
}

/// Set `slot.command` to the bridge: wrapping the user's command, or refreshing ours.
fn wrap_or_refresh(slot: &mut serde_json::Map<String, Value>, ctl: &str) -> Result<bool, String> {
    let kind = slot.get("type").and_then(Value::as_str);
    if kind != Some("command") {
        let found = kind.unwrap_or("no type");
        return Err(format!(
            "{KEY} has {found}; Flaude only chains status lines of type \"command\""
        ));
    }
    let Some(command) = slot.get("command").and_then(Value::as_str) else {
        return Err(format!(
            "{KEY} has no \"command\" string; refusing to touch it"
        ));
    };
    let chain = match parse_ours(command) {
        Some(ours) => ours.chain,
        None => Some(command.to_owned()),
    };
    // An empty command is no status line at all: install the plain bridge, not an empty
    // `else` branch.
    let chain = chain.filter(|chain| !chain.is_empty());
    let wanted = checked_bridge_command(ctl, chain.as_deref())?;
    if wanted == command {
        return Ok(false);
    }
    slot.insert("command".into(), Value::String(wanted));
    Ok(true)
}

/// Remove the bridge: restore the wrapped command exactly, or take back what Flaude added
/// when it wrapped nothing. Returns whether anything changed.
pub fn unmerge(root: &mut Value) -> Result<bool, String> {
    let obj = root
        .as_object_mut()
        .ok_or("top-level JSON value is not an object")?;
    let Some(ours) = obj
        .get(KEY)
        .and_then(|slot| slot.get("command"))
        .and_then(Value::as_str)
        .and_then(parse_ours)
    else {
        return Ok(false);
    };
    match ours.chain {
        Some(original) => restore(obj, original),
        None => drop_added(obj),
    }
    Ok(true)
}

/// Put the user's original command back in place, leaving every other field as it is.
fn restore(obj: &mut serde_json::Map<String, Value>, original: String) {
    if let Some(slot) = obj.get_mut(KEY).and_then(Value::as_object_mut) {
        slot.insert("command".into(), Value::String(original));
    }
}

/// Take back what Flaude wrote into a slot it created: the command and the `type` it added.
/// Fields the user has added since (`padding`, `refreshInterval`, a `type` of their own)
/// stay, and the slot itself goes only when nothing else is left in it.
fn drop_added(obj: &mut serde_json::Map<String, Value>) {
    let Some(slot) = obj.get_mut(KEY).and_then(Value::as_object_mut) else {
        return;
    };
    slot.shift_remove("command");
    if slot.get("type").and_then(Value::as_str) == Some("command") {
        slot.shift_remove("type");
    }
    if slot.is_empty() {
        obj.shift_remove(KEY);
    }
}

/// Install (`install = true`) or uninstall the bridge in `path`, with `ctl` as the
/// `flaude-ctl` path to embed.
pub fn apply(path: &Path, install: bool, dry_run: bool, ctl: &str) -> Result<Outcome, String> {
    install::apply_edit(path, dry_run, |root| {
        if install {
            merge(root, ctl)
        } else {
            unmerge(root)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const CTL: &str = "/Applications/Flaude.app/Contents/MacOS/flaude-ctl";

    /// Original commands that turned the earlier one-line fallback into a syntax error,
    /// and others with characters a shell treats specially.
    const ORIGINALS: [&str; 9] = [
        "~/sl.sh # mine",
        "sleep 0 &",
        "printf 'hi';",
        "cat \\",
        "echo a\necho b",
        "printf '%s' \"it's\"",
        "printf '%s %s' \"$HOME\" $((6*7))",
        "printf '%s' `printf backticks`",
        "printf '✓ ünïcödé → 日本'",
    ];

    fn status_line(command: &str) -> String {
        bridge_command(CTL, Some(command))
    }

    /// A `flaude-ctl` that exists and prints a marker instead of running the bridge.
    fn fake_ctl() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flaude-ctl");
        std::fs::write(&path, "#!/bin/sh\nprintf 'BRIDGE:%s\\n' \"$*\"\n").unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&path, mode).unwrap();
        (dir, path.display().to_string())
    }

    /// Run `command` through `sh -c` with `input` on its stdin.
    fn run_shell(command: &str, input: &[u8]) -> std::process::Output {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    /// Whether `sh -n` accepts `command`.
    fn shell_accepts(command: &str) -> bool {
        Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(command)
            .output()
            .unwrap()
            .status
            .success()
    }

    /// The second-generation installed line: everything on one line.
    fn second_generation(ctl: &str, chain: &str) -> String {
        format!(
            "if [ -x {ctl} ]; then {ctl} statusline --chain-b64 {}; else {chain}; fi",
            base64::encode(chain.as_bytes())
        )
    }

    #[test]
    fn fields_come_from_the_docs_schema() {
        // Shape of the "Full JSON schema" example on code.claude.com/docs/en/statusline
        let raw = br#"{"cwd":"/current/working/directory","session_id":"abc123...","session_name":"my-session","transcript_path":"/path/to/transcript.jsonl","model":{"id":"claude-opus-5-5","display_name":"Opus"},"version":"2.1.90","cost":{"total_cost_usd":0.01234}}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.session_id.as_deref(), Some("abc123..."));
        assert_eq!(fields.session_name.as_deref(), Some("my-session"));
        assert_eq!(fields.model.as_deref(), Some("Opus"));
        // the request carries the typed fields and nothing else
        let line = serde_json::to_string(&request(&fields, "tab-1")).unwrap();
        assert!(line.contains(r#""method":"session.info""#));
        assert!(line.contains(r#""session_name":"my-session""#));
        assert!(!line.contains("transcript_path") && !line.contains("/current/working"));
    }

    #[test]
    fn fields_are_sanitized_capped_and_optional() {
        let raw = br#"{"session_id":"s1","session_name":"Auth\n refactor\t\u0007","model":{"display_name":"Opus 4.6"}}"#;
        let fields = parse_fields(raw, false);
        assert_eq!(fields.session_name.as_deref(), Some("Auth refactor"));
        assert_eq!(fields.model.as_deref(), Some("Opus 4.6"));
        let long = "T".repeat(MAX_TITLE_CHARS + 5);
        let raw = format!(r#"{{"session_name":"{long}","model":{{"display_name":"{long}"}}}}"#);
        let fields = parse_fields(raw.as_bytes(), false);
        assert_eq!(
            fields.session_name.map(|name| name.chars().count()),
            Some(MAX_TITLE_CHARS)
        );
        assert_eq!(
            fields.model.map(|m| m.chars().count()),
            Some(MAX_NAME_CHARS)
        );
        // absent when the session has neither a custom nor an AI title (docs)
        assert_eq!(
            parse_fields(br#"{"session_id":"s1"}"#, false).session_name,
            None
        );
        assert_eq!(parse_fields(b"{}", false), StatusFields::default());
        assert_eq!(parse_fields(b"not json", false), StatusFields::default());
        assert_eq!(
            parse_fields(br#"{"session_name":"x"}"#, true),
            StatusFields::default()
        );
        assert_eq!(
            parse_fields(
                br#"{"session_id":5,"session_name":null,"model":"Opus"}"#,
                false
            ),
            StatusFields::default()
        );
    }

    #[test]
    fn the_bridge_command_wraps_the_users_command() {
        assert_eq!(
            bridge_command(CTL, None),
            format!("if [ -x {CTL} ]; then {CTL} statusline; else :; fi")
        );
        // the fallback stands on its own line, closed by the comment line, then `fi`
        let wrapped = status_line("~/.claude/statusline.sh");
        assert_eq!(
            wrapped,
            format!(
                "if [ -x {CTL} ]; then {CTL} statusline --chain-b64 {}; \
                 else\n~/.claude/statusline.sh\n{FALLBACK_END}\nfi",
                base64::encode(b"~/.claude/statusline.sh")
            )
        );
        assert_eq!(
            parse_ours(&wrapped).map(|o| o.chain),
            Some(Some("~/.claude/statusline.sh".into()))
        );
        assert_eq!(
            parse_ours(&bridge_command(CTL, None)).map(|o| o.chain),
            Some(None)
        );
        // a path with spaces is quoted, and still recognized
        let quoted = bridge_command("/Users/a b/flaude-ctl", Some("echo hi"));
        assert!(quoted.starts_with("if [ -x '/Users/a b/flaude-ctl' ]; then "));
        assert_eq!(
            parse_ours(&quoted).map(|o| o.chain),
            Some(Some("echo hi".into()))
        );
        // a path with a single quote survives the quoting round trip
        let odd = bridge_command("/Users/o'b/flaude-ctl", Some("echo hi"));
        assert_eq!(
            parse_ours(&odd).map(|o| o.chain),
            Some(Some("echo hi".into()))
        );
    }

    #[test]
    fn every_original_command_still_runs_when_the_binary_is_missing() {
        let missing = "/nonexistent dir/Flaude.app/flaude-ctl";
        let (_dir, fake) = fake_ctl();
        for original in ORIGINALS {
            let installed = bridge_command(missing, Some(original));
            assert!(shell_accepts(&installed), "{original:?}: {installed}");
            // the fallback gives exactly what the user's own command gives
            let direct = run_shell(original, b"json");
            let fallback = run_shell(&installed, b"json");
            assert_eq!(fallback.status.code(), direct.status.code(), "{original:?}");
            assert_eq!(fallback.stdout, direct.stdout, "{original:?}");
            // with a flaude-ctl in place the bridge runs instead, and nothing else
            let bridged = run_shell(&bridge_command(&fake, Some(original)), b"json");
            assert_eq!(bridged.status.code(), Some(0), "{original:?}");
            assert!(
                bridged
                    .stdout
                    .starts_with(b"BRIDGE:statusline --chain-b64 "),
                "{original:?}: {:?}",
                bridged.stdout
            );
            assert!(bridged.stderr.is_empty(), "{original:?}");
        }
    }

    /// One installed line of an earlier generation, carrying `original` in its
    /// `--chain-b64`: installing rewrites it as the current line, and uninstalling either
    /// restores `original` byte for byte.
    fn check_legacy_line(original: &str, legacy: String) {
        let mut root = json!({"statusLine": {"type": "command", "command": legacy, "padding": 2}});
        assert!(merge(&mut root, CTL).unwrap(), "{legacy}");
        let command = root["statusLine"]["command"].as_str().unwrap();
        assert_eq!(command, status_line(original));
        assert!(shell_accepts(command), "{command}");
        assert_eq!(root["statusLine"]["padding"], 2);
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(root["statusLine"]["command"], original);
        let mut root = json!({"statusLine": {"type": "command", "command": legacy}});
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(root["statusLine"]["command"], original);
    }

    /// The no-chain forms: the first generation is rewritten, the guarded one is already
    /// the current form; uninstalling either drops the slot again.
    fn check_no_chain_forms() {
        let plain = format!("{CTL} statusline");
        assert_eq!(parse_ours(&plain).map(|o| o.chain), Some(None));
        let mut root = json!({"statusLine": {"type": "command", "command": plain}});
        assert!(merge(&mut root, CTL).unwrap());
        assert_eq!(root["statusLine"]["command"], bridge_command(CTL, None));
        assert!(unmerge(&mut root).unwrap());
        assert!(root.get("statusLine").is_none());
        let guarded = format!("if [ -x {CTL} ]; then {CTL} statusline; else :; fi");
        assert_eq!(parse_ours(&guarded).map(|o| o.chain), Some(None));
        let mut root = json!({"statusLine": {"type": "command", "command": guarded}});
        assert!(!merge(&mut root, CTL).unwrap());
        assert!(unmerge(&mut root).unwrap());
        assert!(root.get("statusLine").is_none());
    }

    #[test]
    fn both_earlier_generations_are_recognized_upgraded_and_restored() {
        for original in ORIGINALS {
            // first generation: the bare bridge command
            let plain = format!(
                "{CTL} statusline --chain-b64 {}",
                base64::encode(original.as_bytes())
            );
            // second generation: one line, which several of these commands break
            let one_line = second_generation(CTL, original);
            let recovered = Some(Some(original.to_owned()));
            assert_eq!(parse_ours(&plain).map(|o| o.chain), recovered, "{plain}");
            assert_eq!(parse_ours(&one_line).map(|o| o.chain), recovered);
            check_legacy_line(original, plain);
            check_legacy_line(original, one_line);
        }
        check_no_chain_forms();
    }

    #[test]
    fn install_refuses_a_command_the_shell_cannot_parse() {
        // the user's own line is already broken: it is left exactly as it is
        for broken in ["echo \"unterminated", "if true; then echo a"] {
            assert!(!shell_accepts(broken), "{broken}");
            let mut root = json!({"statusLine": {"type": "command", "command": broken}});
            let error = merge(&mut root, CTL).unwrap_err();
            assert!(
                error.starts_with("refusing to install the Flaude status-line bridge"),
                "{error}"
            );
            assert!(error.contains("sh -n"), "{error}");
            assert_eq!(root["statusLine"]["command"], broken);
            // nothing reaches the file either
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            std::fs::write(&path, install::render(&root)).unwrap();
            let original = std::fs::read_to_string(&path).unwrap();
            assert!(apply(&path, true, false, CTL).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn uninstall_keeps_the_fields_the_user_added_to_our_slot() {
        // Flaude created the slot and the user added a field since: only ours go
        let ours = bridge_command(CTL, None);
        let mut root = json!({"statusLine": {"type": "command", "command": ours, "padding": 2}});
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(root, json!({"statusLine": {"padding": 2}}));
        // a type of the user's own stays too
        let mut root =
            json!({"statusLine": {"refreshInterval": 5, "command": ours, "type": "static"}});
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(
            root,
            json!({"statusLine": {"type": "static", "refreshInterval": 5}})
        );
        // nothing else in it: the whole slot goes, as before
        let mut root = json!({"model": "opus", "statusLine": {"type": "command", "command": ours}});
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(root, json!({"model": "opus"}));
        assert!(!unmerge(&mut root).unwrap());
        // a wrapped command keeps every field, as before
        let mut root = json!({"statusLine": {"type": "command", "command": status_line("echo mine"), "padding": 2}});
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(
            root,
            json!({"statusLine": {"type": "command", "command": "echo mine", "padding": 2}})
        );
    }

    #[test]
    fn the_fallback_runs_the_original_command_when_the_binary_is_missing() {
        let missing = "/nonexistent dir/Flaude.app/flaude-ctl";
        let command = bridge_command(missing, Some("cat; printf ' | original'"));
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(&command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"json").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "json | original");
        assert!(output.stderr.is_empty());
        // the fallback's exit status is the original command's
        let output = Command::new("sh")
            .arg("-c")
            .arg(bridge_command(missing, Some("exit 3")))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(3));
        // with no original command the fallback prints nothing and exits 0
        let output = Command::new("sh")
            .arg("-c")
            .arg(bridge_command(missing, None))
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
    }

    #[test]
    fn other_commands_are_not_ours() {
        let ctl = "/x/flaude-ctl";
        let commands = [
            "~/.claude/statusline.sh".to_string(),
            "flaude-ctl statusline.sh".to_string(),
            "flaude-ctl statusline --chain-b64 not base64!".to_string(),
            "/x/other-ctl statusline".to_string(),
            "echo flaude-ctl statusline".to_string(),
            // a guarded line whose fallback is not the one Flaude writes
            format!("if [ -x {ctl} ]; then {ctl} statusline; else echo mine; fi"),
            // the test and the command name different binaries
            format!("if [ -x {ctl} ]; then /y/flaude-ctl statusline; else :; fi"),
            // the fallback on its own line but without the comment line Flaude writes
            format!(
                "if [ -x {ctl} ]; then {ctl} statusline --chain-b64 {}; else\necho mine\nfi",
                base64::encode(b"echo mine")
            ),
        ];
        for command in commands {
            assert_eq!(parse_ours(&command), None, "{command}");
        }
    }

    #[test]
    fn install_on_an_empty_object_then_uninstall_removes_the_slot() {
        let mut root = json!({"model": "opus"});
        assert!(merge(&mut root, CTL).unwrap());
        assert_eq!(
            root["statusLine"],
            json!({"type": "command", "command": bridge_command(CTL, None)})
        );
        assert_eq!(root["model"], "opus");
        // already ours: nothing changes
        assert!(!merge(&mut root, CTL).unwrap());
        // uninstall removes what Flaude created and leaves the rest
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(root, json!({"model": "opus"}));
        assert!(!unmerge(&mut root).unwrap());
        // a null slot counts as absent
        let mut root = json!({"statusLine": null});
        assert!(merge(&mut root, CTL).unwrap());
        assert_eq!(root["statusLine"]["command"], bridge_command(CTL, None));
    }

    #[test]
    fn install_wraps_an_existing_command_and_keeps_every_other_field() {
        let original = json!({
            "statusLine": {
                "type": "command",
                "command": "~/.claude/statusline.sh",
                "padding": 2,
                "refreshInterval": 5
            },
            "model": "opus"
        });
        let mut root = original.clone();
        assert!(merge(&mut root, CTL).unwrap());
        let slot = &root["statusLine"];
        assert_eq!(slot["type"], "command");
        assert_eq!(slot["padding"], 2);
        assert_eq!(slot["refreshInterval"], 5);
        assert_eq!(slot["command"], status_line("~/.claude/statusline.sh"));
        // idempotent
        let snapshot = root.clone();
        assert!(!merge(&mut root, CTL).unwrap());
        assert_eq!(root, snapshot);
        // a moved app refresh the path in place, keeping the wrapped command
        let moved = "/opt/Flaude.app/Contents/MacOS/flaude-ctl";
        assert!(merge(&mut root, moved).unwrap());
        assert_eq!(
            root["statusLine"]["command"],
            bridge_command(moved, Some("~/.claude/statusline.sh"))
        );
        // uninstall restores the original command exactly
        assert!(unmerge(&mut root).unwrap());
        assert_eq!(root, original);
    }

    #[test]
    fn install_refuses_other_types_and_bad_shapes() {
        let mut root = json!({"statusLine": {"type": "static", "text": "hi"}});
        let error = merge(&mut root, CTL).unwrap_err();
        assert!(error.contains("\"command\""), "{error}");
        assert_eq!(root["statusLine"]["type"], "static");
        let mut root = json!({"statusLine": {"type": "command"}});
        assert!(
            merge(&mut root, CTL)
                .unwrap_err()
                .contains("\"command\" string")
        );
        let mut root = json!({"statusLine": []});
        assert!(merge(&mut root, CTL).unwrap_err().contains("not an object"));
        let mut root = json!([]);
        assert!(merge(&mut root, CTL).is_err());
        // uninstall leaves a foreign status line alone
        let mut root = json!({"statusLine": {"type": "command", "command": "mine.sh"}});
        assert!(!unmerge(&mut root).unwrap());
        assert_eq!(root["statusLine"]["command"], "mine.sh");
    }

    #[test]
    fn apply_through_a_file_round_trips_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut root = json!({
            "statusLine": {"type": "command", "command": "~/.claude/statusline.sh", "padding": 2}
        });
        install::merge(&mut root, crate::install::Agent::Claude).unwrap();
        let original = install::render(&root);
        std::fs::write(&path, &original).unwrap();
        assert!(matches!(
            apply(&path, true, false, CTL).unwrap(),
            Outcome::Written { backup: Some(_) }
        ));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("statusline --chain-b64")
        );
        assert!(matches!(
            apply(&path, true, false, CTL).unwrap(),
            Outcome::Unchanged
        ));
        assert!(matches!(
            apply(&path, false, false, CTL).unwrap(),
            Outcome::Written { backup: Some(_) }
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        // hooks and the bridge live side by side in one file
        let mut both = root.clone();
        assert!(merge(&mut both, CTL).unwrap());
        assert_eq!(
            both["hooks"]["Stop"][0]["hooks"][0]["command"],
            crate::install::hook_command(crate::install::Agent::Claude, "Stop")
        );
    }
}
