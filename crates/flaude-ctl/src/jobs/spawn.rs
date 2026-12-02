//! `spawn`: create a job folder and ask the app to open its worker tab (SPEC §3.19.4a,
//! §3.19.5). The spawn lock serialises "count running + mkdir", so the cap cannot be
//! exceeded by concurrent spawns. If the app refuses or is absent, the folder is deleted:
//! there is no background-process fallback (SPEC §3.19.4a).

use crate::jobs::display;
use crate::jobs::harness;
use crate::jobs::lock;
use crate::jobs::root::ensure_jobs_root;
use crate::jobs::store::{self, JobPaths, NewJob};
use flaude_proto::protocol::TabNewParams;
use flaude_proto::{Client, Request, TabInfo};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long the app may take to answer the `tab.new` request.
const APP_TIMEOUT: Duration = Duration::from_secs(5);

/// Everything `spawn` was given on the command line.
pub struct SpawnArgs {
    /// The harness name; must be in the config's `[workers]` table (SPEC §3.19.2).
    pub harness: String,
    /// The task text, or `@file` to read it from a file.
    pub task: String,
    /// The job's working directory: absolute, relative to the caller's, or the caller's
    /// own directory when absent.
    pub cwd: Option<PathBuf>,
    /// Explicit control socket (`--socket`), else `$FLAUDE_SOCKET`, else discovery.
    pub socket: Option<PathBuf>,
}

/// Create the job and open its worker tab; returns the line to print, `job <id> <folder>`.
pub fn spawn(args: SpawnArgs) -> Result<String, String> {
    let root = ensure_jobs_root()?;
    let table = harness::load(harness::config_path().as_deref());
    if table.template(&args.harness).is_none() {
        return Err(unknown_harness(&args.harness));
    }
    let task = resolve_task(&args.task)?;
    let cwd = resolve_cwd(args.cwd.as_deref())?;
    let parent = std::env::var("FLAUDE_TAB_ID")
        .ok()
        .filter(|id| !id.is_empty());
    let new_job = NewJob {
        harness: &args.harness,
        cwd: &cwd,
        parent_tab: parent.as_deref(),
        task: &task,
    };
    let (id, paths) = claim_job(&root, new_job, table.max_running)?;
    let tab = TabLook {
        title: display::tab_title(&args.harness, &task),
        cwd: cwd.clone(),
    };
    let opened = open_tab(&paths, &tab, parent.as_deref(), args.socket.as_deref());
    match opened {
        Ok(_) => Ok(format!("job {id} {}", paths.folder.display())),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&paths.folder);
            Err(format!("cannot open the worker tab for job {id}: {error}"))
        }
    }
}

/// Why a harness name cannot run: only names in the config's table are accepted, so an
/// orchestrator can never supply a command (SPEC §3.19.2).
fn unknown_harness(name: &str) -> String {
    let shown = harness::config_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "the config file".to_string());
    format!("unknown harness {name}; add it to [workers] of {shown}")
}

/// The task text: `@file` reads the file, anything else is the text itself. The size limit
/// is checked when the job folder is written (SPEC §3.19.2).
fn resolve_task(task: &str) -> Result<String, String> {
    let Some(file) = task.strip_prefix('@') else {
        return Ok(task.to_string());
    };
    std::fs::read_to_string(file)
        .map_err(|error| format!("cannot read the task file {file}: {error}"))
}

/// The caller's working directory, as far as it can be known.
fn caller_cwd() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|error| format!("cannot resolve --cwd: {error}"))
}

/// The job's working directory (SPEC §3.19.1a `--cwd`): absolute as given, relative joined
/// to the caller's directory, absent meaning the caller's directory.
fn resolve_cwd(cwd: Option<&Path>) -> Result<String, String> {
    let base = match cwd {
        Some(cwd) if cwd.is_absolute() => cwd.to_path_buf(),
        Some(cwd) => caller_cwd()?.join(cwd),
        None => caller_cwd()?,
    };
    if !base.is_dir() {
        return Err(format!("--cwd {} is not a directory", base.display()));
    }
    Ok(base.display().to_string())
}

/// Under the spawn lock: refuse past the running cap, then claim the folder (SPEC
/// §3.19.5). Pending jobs count towards the cap with running ones: a burst of spawns must
/// not slip past the limit just because the wrappers have not started yet.
fn claim_job(root: &Path, job: NewJob, cap: u32) -> Result<(u64, JobPaths), String> {
    let lock_path = root.join(".spawn.lock");
    let spawn_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)
        .map_err(|error| format!("cannot open {}: {error}", lock_path.display()))?;
    lock::exclusive_blocking(&spawn_lock)
        .map_err(|error| format!("cannot lock {}: {error}", lock_path.display()))?;
    let now = store::now_ms();
    let active: Vec<u64> = store::list_jobs(root, now)
        .map_err(|error| format!("cannot list the jobs: {error}"))?
        .into_iter()
        .filter(|row| row.state.is_active())
        .map(|row| row.id)
        .collect();
    if active.len() >= cap as usize {
        let ids: Vec<String> = active.iter().map(|id| id.to_string()).collect();
        return Err(format!("busy {} running: {}", active.len(), ids.join(" ")));
    }
    store::create_job(root, job).map_err(|error| format!("cannot create the job folder: {error}"))
}

/// How the worker tab looks in the sidebar: what it was asked, and the project directory
/// the harness works in (the wrapper finds its job folder by id, so the tab's own directory
/// is free to be the one the user recognises).
struct TabLook {
    title: String,
    cwd: String,
}

/// Ask the app to open the worker tab (SPEC §3.19.4a): an ordinary nested tab whose shell
/// runs `flaude-ctl run-job <id>`, nested under the tab that called `spawn`.
fn open_tab(
    paths: &JobPaths,
    tab: &TabLook,
    parent: Option<&str>,
    socket: Option<&Path>,
) -> Result<TabInfo, String> {
    let id = paths.id().ok_or("the job folder is not an id")?;
    let sock = crate::jobs::discover_socket(socket, None)?;
    let params = TabNewParams {
        cwd: Some(tab.cwd.clone()),
        title: Some(tab.title.clone()),
        parent_tab_id: parent.map(|parent| parent.to_string()),
        run: Some(format!("flaude-ctl run-job {id}")),
    };
    let mut client = Client::connect(&sock, APP_TIMEOUT)
        .map_err(|error| format!("{} does not answer: {error}", sock.display()))?;
    let response = client
        .call(Request::TabNew(params))
        .map_err(|error| format!("{} refused the tab: {error}", sock.display()))?;
    response
        .result_as::<TabInfo>()
        .map_err(|error| format!("the app's answer made no sense: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_text_is_taken_verbatim_or_from_a_file() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("task.txt");
        std::fs::write(&file, "from a file\n").unwrap();
        assert_eq!(resolve_task("plain text").unwrap(), "plain text");
        assert_eq!(
            resolve_task(&format!("@{}", file.display())).unwrap(),
            "from a file\n"
        );
        let error = resolve_task("@/nonexistent/file.md").err().unwrap();
        assert!(error.contains("cannot read the task file"), "{error}");
    }

    #[test]
    fn cwd_resolves_against_the_caller() {
        let t = tempfile::tempdir().unwrap();
        let here = caller_cwd().unwrap();
        let absolute = resolve_cwd(Some(t.path())).unwrap();
        assert_eq!(absolute, t.path().display().to_string());
        // An existing relative directory is joined to the caller's directory.
        let joined = resolve_cwd(Some(Path::new("src"))).unwrap();
        assert_eq!(joined, here.join("src").display().to_string());
        let absent = resolve_cwd(Some(Path::new("/nonexistent/dir")))
            .err()
            .unwrap();
        assert!(absent.contains("is not a directory"), "{absent}");
    }
}
