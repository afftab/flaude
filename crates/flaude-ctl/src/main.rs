//! `flaude-ctl` entry point: argument parsing and command dispatch.

use clap::{Parser, Subcommand};
use flaude_ctl::{doctor, hook, install, jobs, statusline};
use flaude_proto::protocol::{TabFocusParams, TabNewParams, TabPinParams, TabRenameParams};
use flaude_proto::{
    Client, ProtoError, Request, TabInfo, TabListResult, clean_title, validate_run,
};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "flaude-ctl",
    version,
    about = "Control Flaude and wire up agent hooks"
)]
struct Cli {
    /// Control socket path (default: $FLAUDE_SOCKET, else the single live socket in the run dir)
    #[arg(long, global = true)]
    socket: Option<PathBuf>,
    /// Run directory used for socket discovery
    #[arg(long, global = true, env = "FLAUDE_RUN_DIR")]
    run_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Forward an agent hook event (always exits 0, silent outside Flaude)
    Hook { agent: String, event: String },
    /// Manage tabs
    Tab {
        #[command(subcommand)]
        cmd: TabCmd,
    },
    /// Check that the app responds
    Ping,
    /// Diagnose why a tab shows no agent activity or sub-agent rows (read-only; run it in a tab)
    Doctor(DoctorArgs),
    /// Add Flaude hook entries to an agent's config
    InstallHooks(HookArgs),
    /// Remove Flaude hook entries from an agent's config
    UninstallHooks(HookArgs),
    /// The Claude Code status-line bridge (SPEC §3.11.2): report the session title, then run
    /// the wrapped command, if any
    Statusline {
        /// base64 of the status-line command to chain to after reporting
        #[arg(long, value_name = "BASE64")]
        chain_b64: Option<String>,
    },
    /// Wrap Claude Code's status line so Flaude learns the session title (SPEC §3.11.3)
    InstallStatusline(SettingsArgs),
    /// Unwrap Claude Code's status line again
    UninstallStatusline(SettingsArgs),
    /// Hand a task to a worker: create a job and open its tab (SPEC §3.19.1a)
    Spawn {
        /// Harness from the config's [workers] table
        harness: String,
        /// Task text, or @file to read the task from a file
        task: String,
        /// Working directory of the job (default: this directory)
        #[arg(long)]
        cwd: Option<String>,
    },
    /// Block until the first listed job finishes or is lost (SPEC §3.19.1b)
    Wait {
        /// Job ids to watch
        ids: Vec<u64>,
        /// Give up after this many seconds, printing `<id> running` (default 90)
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// List jobs and their states (SPEC §3.19.1c)
    Jobs,
    /// End a running job (SPEC §3.19.1c)
    Kill {
        /// The job id, as `spawn` printed it
        id: u64,
    },
    /// Run one job's harness in this terminal; `spawn` opens tabs for it (SPEC §3.19.4b)
    #[command(hide = true)]
    RunJob {
        /// The job id, as `spawn` printed it
        id: u64,
    },
}

#[derive(clap::Args)]
struct HookArgs {
    /// Agent: claude
    agent: AgentArg,
    /// Show the diff and write nothing
    #[arg(long)]
    dry_run: bool,
    /// Config file to edit (default: $CLAUDE_CONFIG_DIR/settings.json or ~/.claude/settings.json)
    #[arg(long, alias = "hooks-file")]
    settings: Option<PathBuf>,
}

/// `doctor`.
#[derive(clap::Args)]
struct DoctorArgs {
    /// Claude Code settings file to check (default: $CLAUDE_CONFIG_DIR/settings.json or ~/.claude/settings.json)
    #[arg(long)]
    settings: Option<PathBuf>,
}

/// `install-statusline` / `uninstall-statusline`.
#[derive(clap::Args)]
struct SettingsArgs {
    /// Show the diff and write nothing
    #[arg(long)]
    dry_run: bool,
    /// Settings file to edit (default: $CLAUDE_CONFIG_DIR/settings.json or ~/.claude/settings.json)
    #[arg(long)]
    settings: Option<PathBuf>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum AgentArg {
    Claude,
}

#[derive(Subcommand)]
enum TabCmd {
    /// Create a tab, by default nested under the tab the command runs in (SPEC §3.9.5)
    New {
        /// Working directory of the new tab (default: the parent tab's)
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// Command to run in the new tab's shell, as if typed and submitted
        #[arg(long)]
        run: Option<String>,
        /// Nest the new tab under this tab id (default: $FLAUDE_TAB_ID)
        #[arg(long, conflicts_with = "no_parent")]
        parent: Option<String>,
        /// Create a top-level tab even inside a Flaude tab
        #[arg(long)]
        no_parent: bool,
    },
    List {
        #[arg(long)]
        json: bool,
    },
    Focus {
        id: String,
    },
    Rename {
        id: String,
        title: String,
    },
    /// Pin a tab (SPEC §3.17.3); the id defaults to $FLAUDE_TAB_ID
    Pin {
        id: Option<String>,
    },
    /// Unpin a tab; the id defaults to $FLAUDE_TAB_ID
    Unpin {
        id: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Cmd::Hook { agent, event } = &cli.cmd {
        hook::run(agent, event);
        return ExitCode::SUCCESS;
    }
    if let Cmd::Statusline { chain_b64 } = &cli.cmd {
        return statusline::run(chain_b64.as_deref());
    }
    if let Cmd::RunJob { id } = &cli.cmd {
        return ExitCode::from(jobs::run::run(*id) as u8);
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("flaude-ctl: {e}");
            ExitCode::FAILURE
        }
    }
}

fn discover(cli: &Cli) -> Result<PathBuf, String> {
    jobs::discover_socket(cli.socket.as_deref(), cli.run_dir.as_deref())
}

fn call(cli: &Cli, req: Request) -> Result<flaude_proto::Response, String> {
    let sock = discover(cli)?;
    let mut c = Client::connect(&sock, Duration::from_secs(5))
        .map_err(|e| format!("cannot connect to {}: {e}", sock.display()))?;
    c.call(req).map_err(|e| match e {
        ProtoError::Timeout => "request timed out".to_string(),
        e => e.to_string(),
    })
}

fn call_ok(cli: &Cli, req: Request) -> Result<flaude_proto::Response, String> {
    let r = call(cli, req)?;
    if r.ok {
        Ok(r)
    } else {
        let e = r.error.unwrap_or_else(|| flaude_proto::ErrorBody {
            code: "internal".into(),
            message: "unknown error".into(),
        });
        Err(format!("{}: {}", e.code, e.message))
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match &cli.cmd {
        Cmd::Hook { .. } | Cmd::Statusline { .. } => unreachable!("handled in main"),
        Cmd::Ping => ping(&cli),
        Cmd::Doctor(args) => doctor_cmd(&cli, args),
        Cmd::Tab { cmd } => tab_command(&cli, cmd),
        Cmd::InstallHooks(args) => hooks_cmd(args, true),
        Cmd::UninstallHooks(args) => hooks_cmd(args, false),
        Cmd::InstallStatusline(args) => statusline_cmd(args, true),
        Cmd::UninstallStatusline(args) => statusline_cmd(args, false),
        Cmd::Spawn { harness, task, cwd } => spawn_cmd(&cli, harness, task, cwd.clone()),
        Cmd::Wait { ids, timeout } => wait_cmd(ids, *timeout),
        Cmd::Jobs => jobs_cmd(),
        Cmd::Kill { id } => kill_cmd(*id),
        Cmd::RunJob { .. } => unreachable!("handled in main"),
    }
}

/// `spawn` (SPEC §3.19.1a): one short line, `job <id> <folder>`.
fn spawn_cmd(cli: &Cli, harness: &str, task: &str, cwd: Option<String>) -> Result<(), String> {
    let args = jobs::spawn::SpawnArgs {
        harness: harness.to_string(),
        task: task.to_string(),
        cwd: cwd.map(PathBuf::from),
        socket: cli.socket.clone(),
    };
    let line = jobs::spawn::spawn(args)?;
    println!("{line}");
    Ok(())
}

/// `wait` (SPEC §3.19.1b): block, no polling, for the first job to end.
fn wait_cmd(ids: &[u64], timeout: Option<u64>) -> Result<(), String> {
    let seconds = timeout.unwrap_or(jobs::wait::DEFAULT_TIMEOUT.as_secs());
    let args = jobs::wait::WaitArgs {
        ids: ids.to_vec(),
        timeout: Duration::from_secs(seconds),
    };
    jobs::wait::wait(args)
}

/// `jobs` (SPEC §3.19.1c): id, state, harness, age; one line per job.
fn jobs_cmd() -> Result<(), String> {
    let root = jobs::root::jobs_root()?;
    let now = jobs::store::now_ms();
    let rows = jobs::store::list_jobs(&root, now).map_err(|error| error.to_string())?;
    for row in rows {
        let age = jobs::store::format_age(row.age);
        println!("{} {} {} {}", row.id, row.state.name(), row.harness, age);
    }
    Ok(())
}

/// `kill` (SPEC §3.19.1c): SIGTERM to the wrapper, which forwards it to the harness.
fn kill_cmd(id: u64) -> Result<(), String> {
    let root = jobs::root::jobs_root()?;
    match jobs::store::kill(&root, id)? {
        jobs::store::KillOutcome::Signalled { pid } => println!("killed {id} (pid {pid})"),
        jobs::store::KillOutcome::NotRunning { state } => {
            return Err(format!("job {id} is {}, nothing to kill", state.name()));
        }
        jobs::store::KillOutcome::NoSuchJob => return Err(format!("no such job {id}")),
    }
    Ok(())
}

/// Claude Code's user settings file: explicit `--settings`, else `$CLAUDE_CONFIG_DIR`, else
/// `~/.claude/settings.json` (the hooks installer uses the same rule).
fn claude_settings_path(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    match explicit {
        Some(path) => Ok(path),
        None => {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
            install::Agent::Claude.default_path(home.as_deref(), config_dir.as_deref())
        }
    }
}

/// `install-statusline` / `uninstall-statusline` (SPEC §3.11.3).
fn statusline_cmd(args: &SettingsArgs, install_mode: bool) -> Result<(), String> {
    let path = claude_settings_path(args.settings.clone())?;
    let ctl = std::env::current_exe()
        .map_err(|error| format!("cannot locate the running flaude-ctl: {error}"))?;
    let outcome = statusline::apply(
        &path,
        install_mode,
        args.dry_run,
        &ctl.display().to_string(),
    )?;
    let verb = if install_mode { "install" } else { "uninstall" };
    let already = if install_mode {
        "already installed"
    } else {
        "no Flaude status line found"
    };
    report(
        &outcome,
        &path,
        verb,
        "the Flaude status-line bridge",
        already,
    );
    Ok(())
}

/// Print what an install or uninstall did (hooks and status line share the shape).
fn report(outcome: &install::Outcome, path: &Path, verb: &str, subject: &str, already: &str) {
    match outcome {
        install::Outcome::Unchanged => {
            println!(
                "{path}: nothing to {verb} ({already})",
                path = path.display()
            );
        }
        install::Outcome::DryRun(diff) => {
            print!("{diff}");
            println!("(dry run: nothing written)");
        }
        install::Outcome::Written { backup } => {
            if let Some(backup) = backup {
                println!("backup: {}", backup.display());
            }
            println!("{verb}ed {subject} in {}", path.display());
        }
    }
}

/// `doctor`: print one line per link of the hook chain and fail when any is broken.
fn doctor_cmd(cli: &Cli, args: &DoctorArgs) -> Result<(), String> {
    let env = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
    let tab_id = env("FLAUDE_TAB_ID");
    let socket = env("FLAUDE_SOCKET");
    let ctl = env("FLAUDE_CTL");
    let ctl_is_executable = ctl.as_deref().is_some_and(is_executable_file);
    let tab_env = doctor::TabEnv {
        tab_id: tab_id.as_deref(),
        socket: socket.as_deref(),
        ctl: ctl.as_deref(),
        ctl_is_executable,
    };
    let mut findings = doctor::env_findings(&tab_env);
    findings.push(socket_finding(cli));
    let path = claude_settings_path(args.settings.clone())?;
    let settings = read_settings(&path);
    findings.extend(doctor::settings_findings(
        &settings,
        &path.display().to_string(),
    ));
    findings.push(probe_finding(socket.as_deref(), tab_id.as_deref()));
    let mut broken = false;
    for finding in &findings {
        let mark = if finding.ok { "ok  " } else { "FAIL" };
        println!("{mark}  {}", finding.text);
        broken |= !finding.ok;
    }
    if broken {
        return Err("something in the chain above is broken".into());
    }
    println!(
        "everything checks out: if a tab still shows nothing, start a NEW Claude session in it"
    );
    Ok(())
}

fn is_executable_file(path: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn read_settings(path: &Path) -> Result<serde_json::Value, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("cannot read it ({error})"))?;
    serde_json::from_str(&text).map_err(|error| format!("is not valid JSON ({error})"))
}

fn socket_finding(cli: &Cli) -> doctor::Finding {
    match call_ok(cli, Request::Ping) {
        Ok(_) => doctor::Finding::good("the Flaude app answers on its control socket"),
        Err(error) => doctor::Finding::bad(format!("the Flaude app does not answer: {error}")),
    }
}

/// Send a test sub-agent through the exact path a real hook uses, and report whether the app
/// took it. A row for "flaude-doctor" flashes under the tab for a moment.
fn probe_finding(socket: Option<&str>, tab_id: Option<&str>) -> doctor::Finding {
    let (Some(socket), Some(tab_id)) = (socket, tab_id) else {
        return doctor::Finding::bad(
            "no live test: this shell has no FLAUDE_SOCKET / FLAUDE_TAB_ID",
        );
    };
    let payload = br#"{"session_id":"flaude-doctor","agent_id":"flaude-doctor","agent_type":"flaude-doctor"}"#;
    for event in ["SubagentStart", "SubagentStop"] {
        let call = hook::HookCall {
            socket: Path::new(socket),
            tab_id,
            agent: "claude",
            event,
            raw_payload: payload,
            truncated: false,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(2),
        };
        if let Err(error) = hook::send(&call) {
            return doctor::Finding::bad(format!(
                "the test {event} event was not delivered: {error}"
            ));
        }
    }
    doctor::Finding::good(
        "a test sub-agent event reached the app (a row named flaude-doctor flashes under this tab)",
    )
}

fn ping(cli: &Cli) -> Result<(), String> {
    call_ok(cli, Request::Ping)?;
    println!("pong");
    Ok(())
}

fn tab_command(cli: &Cli, cmd: &TabCmd) -> Result<(), String> {
    match cmd {
        TabCmd::New {
            cwd,
            title,
            run,
            parent,
            no_parent,
        } => tab_new(
            cli,
            cwd.clone(),
            title.clone(),
            run.clone(),
            parent.clone(),
            *no_parent,
        ),
        TabCmd::List { json } => tab_list(cli, *json),
        TabCmd::Focus { id } => {
            call_ok(
                cli,
                Request::TabFocus(TabFocusParams { tab_id: id.clone() }),
            )?;
            Ok(())
        }
        TabCmd::Rename { id, title } => {
            let params = TabRenameParams {
                tab_id: id.clone(),
                title: clean_title(title),
            };
            call_ok(cli, Request::TabRename(params))?;
            Ok(())
        }
        TabCmd::Pin { id } => tab_pin(cli, id, true),
        TabCmd::Unpin { id } => tab_pin(cli, id, false),
    }
}

/// `tab pin` / `tab unpin`: the id is the argument, else `$FLAUDE_TAB_ID`.
fn tab_pin(cli: &Cli, id: &Option<String>, pin: bool) -> Result<(), String> {
    let tab_id = id.clone().or_else(|| {
        std::env::var_os("FLAUDE_TAB_ID")
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string_lossy().into_owned())
    });
    let Some(tab_id) = tab_id else {
        return Err("no tab id: pass one or set FLAUDE_TAB_ID".to_string());
    };
    let params = TabPinParams { tab_id };
    let request = if pin {
        Request::TabPin(params)
    } else {
        Request::TabUnpin(params)
    };
    call_ok(cli, request)?;
    Ok(())
}

/// `--cwd` as the caller sees it (SPEC §3.9.5): an absolute path is sent as is; a relative
/// one is joined to the caller's working directory, because the app resolves paths against
/// its own (which is `/` after a Dock launch) and refuses anything but an existing directory.
fn resolve_cwd(cwd: Option<String>) -> Result<Option<String>, String> {
    let Some(cwd) = cwd else {
        return Ok(None);
    };
    if Path::new(&cwd).is_absolute() {
        return Ok(Some(cwd));
    }
    let base = std::env::current_dir()
        .map_err(|error| format!("cannot resolve --cwd {cwd:?}: {error}"))?;
    Ok(Some(base.join(&cwd).to_string_lossy().into_owned()))
}

/// `tab new` (SPEC §3.9.5): validate `--run` and clean `--title` before contacting the app,
/// default the parent to `$FLAUDE_TAB_ID`, and print the new tab's id.
fn tab_new(
    cli: &Cli,
    cwd: Option<String>,
    title: Option<String>,
    run: Option<String>,
    parent: Option<String>,
    no_parent: bool,
) -> Result<(), String> {
    if let Some(command) = run.as_deref()
        && let Err(error) = validate_run(command)
    {
        return Err(error.to_string());
    }
    let cwd = resolve_cwd(cwd)?;
    let title = title.map(|raw| clean_title(&raw));
    let parent_tab_id = match (no_parent, parent) {
        (true, _) => None,
        (false, Some(id)) => Some(id),
        (false, None) => std::env::var_os("FLAUDE_TAB_ID")
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string_lossy().into_owned()),
    };
    let params = TabNewParams {
        cwd,
        title,
        parent_tab_id,
        run,
    };
    let response = call_ok(cli, Request::TabNew(params))?;
    if let Ok(tab) = response.result_as::<TabInfo>() {
        println!("{}", tab.id);
    }
    Ok(())
}

fn tab_list(cli: &Cli, as_json: bool) -> Result<(), String> {
    let response = call_ok(cli, Request::TabList)?;
    let list: TabListResult = response.result_as().map_err(|e| e.to_string())?;
    if as_json {
        let text = serde_json::to_string_pretty(&list.tabs).map_err(|e| e.to_string())?;
        println!("{text}");
        return Ok(());
    }
    for tab in &list.tabs {
        let active = if tab.active { "*" } else { " " };
        let pinned = if tab.pinned { "P" } else { " " };
        println!(
            "{active}{pinned} {}\t{}\t{}\t{}",
            tab.id, tab.status, tab.title, tab.cwd
        );
    }
    Ok(())
}

fn hooks_cmd(a: &HookArgs, install_mode: bool) -> Result<(), String> {
    let agent = match a.agent {
        AgentArg::Claude => install::Agent::Claude,
    };
    let path = match &a.settings {
        Some(p) => p.clone(),
        None => claude_settings_path(None)?,
    };
    let verb = if install_mode { "install" } else { "uninstall" };
    let already = if install_mode {
        "already installed"
    } else {
        "no Flaude hooks found"
    };
    let outcome = install::apply(&path, agent, install_mode, a.dry_run)?;
    report(
        &outcome,
        &path,
        verb,
        &format!("Flaude {} hooks", agent.name()),
        already,
    );
    Ok(())
}
