//! The filesystem side of jobs (SPEC §3.19.3, §3.19.5, §3.19.7): creating job folders,
//! reading the facts the state table needs, writing `status` once, listing and pruning.
//!
//! The id is a counter claimed by `mkdir` itself: a taken id collides and the spawn retries,
//! so concurrent spawns cannot share a folder. Files are owner-only; the jobs root is private
//! (SPEC §3.19.8). The `pid` file is the one stored fact beyond the spec's files: it exists
//! only so `kill` can reach the wrapper, and no state decision ever reads it (SPEC
//! §3.19.4a-§3.19.4c need no pid file; `fcntl(F_GETLK)` cannot report a `flock(2)` holder on
//! macOS, so there is no lock-holder route).

use crate::jobs::lock;
use crate::jobs::state::{self, Facts, JobState, Status};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A task may hold at most this many bytes (SPEC §3.19.2).
pub const MAX_TASK_BYTES: usize = 64 * 1024;

/// Finished jobs older than this are deleted at launch (SPEC §3.19.7).
pub const PRUNE_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The meta.json format version; readers ignore unknown fields.
pub const META_VERSION: u32 = 1;

/// Where one job's files live (SPEC §3.19.3).
#[derive(Clone, Debug)]
pub struct JobPaths {
    /// The job folder `<root>/<id>`.
    pub folder: PathBuf,
}

impl JobPaths {
    /// The paths of job `id` under `root`.
    pub fn new(root: &Path, id: u64) -> JobPaths {
        JobPaths {
            folder: root.join(id.to_string()),
        }
    }

    /// The job's id, from its folder name.
    pub fn id(&self) -> Option<u64> {
        let name = self
            .folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        numeric_name(&name)
    }

    pub fn task(&self) -> PathBuf {
        self.folder.join("task.md")
    }

    pub fn meta(&self) -> PathBuf {
        self.folder.join("meta.json")
    }

    pub fn lock(&self) -> PathBuf {
        self.folder.join("lock")
    }

    pub fn status(&self) -> PathBuf {
        self.folder.join("status")
    }

    pub fn result(&self) -> PathBuf {
        self.folder.join("result.md")
    }

    /// The raw event stream of a worker whose harness streams JSON (SPEC §3.19.13).
    pub fn events(&self) -> PathBuf {
        self.folder.join("events.jsonl")
    }

    pub fn pid(&self) -> PathBuf {
        self.folder.join("pid")
    }
}

/// meta.json (SPEC §3.19.3): what the wrapper needs to run the job. Readers ignore unknown
/// fields, so the app may add its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub version: u32,
    /// The harness name; its template comes from the config's `[workers]` table.
    pub harness: String,
    /// Where the harness runs, absolute.
    pub cwd: String,
    /// The tab that called `spawn`, when it ran inside Flaude.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_tab: Option<String>,
    /// Job start, unix epoch milliseconds: the age of the state table.
    pub start_ms: u64,
}

/// The description `create_job` writes down before any wrapper runs.
pub struct NewJob<'a> {
    pub harness: &'a str,
    pub cwd: &'a str,
    pub parent_tab: Option<&'a str>,
    pub task: &'a str,
}

/// One job as `jobs` lists it.
#[derive(Clone, Debug)]
pub struct JobRow {
    pub id: u64,
    pub state: JobState,
    pub harness: String,
    pub age: Duration,
}

/// This instant, unix epoch milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Claim the next id with `mkdir` and write the job's files (SPEC §3.19.3): `task.md` and
/// `meta.json`, owner-only, the folder 0700. Concurrent spawns each land on their own id.
pub fn create_job(root: &Path, job: NewJob) -> io::Result<(u64, JobPaths)> {
    let task_bytes = job.task.as_bytes();
    if task_bytes.len() > MAX_TASK_BYTES {
        return Err(io::Error::other(format!(
            "task is {} bytes; the limit is {MAX_TASK_BYTES}",
            task_bytes.len()
        )));
    }
    let mut id = highest_id(root)?;
    loop {
        let paths = JobPaths::new(root, id);
        let created = fs::DirBuilder::new().mode(0o700).create(&paths.folder);
        match created {
            Ok(()) => break,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => id += 1,
            Err(error) => return Err(error),
        }
    }
    let paths = JobPaths::new(root, id);
    write_job_files(&paths, job)?;
    Ok((id, paths))
}

/// Write `task.md` and `meta.json` for a freshly claimed job folder.
fn write_job_files(paths: &JobPaths, job: NewJob) -> io::Result<()> {
    let meta = Meta {
        version: META_VERSION,
        harness: job.harness.to_string(),
        cwd: job.cwd.to_string(),
        parent_tab: job.parent_tab.map(|parent| parent.to_string()),
        start_ms: now_ms(),
    };
    write_private_new(&paths.task(), job.task)?;
    let meta_text =
        serde_json::to_string(&meta).map_err(|error| io::Error::other(error.to_string()))?;
    write_private_new(&paths.meta(), &meta_text)
}

/// One more than the highest numeric folder name in `root`; the counter starts at 1.
fn highest_id(root: &Path) -> io::Result<u64> {
    let mut highest = 0;
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        if let Some(id) = numeric_name(&name.to_string_lossy()) {
            highest = highest.max(id);
        }
    }
    Ok(highest + 1)
}

/// A folder name that is a plain decimal number.
fn numeric_name(name: &str) -> Option<u64> {
    name.parse::<u64>().ok()
}

/// Write `text` to `path` as a new owner-only file, refusing to replace whatever is there.
fn write_private_new(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(text.as_bytes())
}

/// Read meta.json. A folder whose meta is missing or unreadable has no facts to give.
pub fn read_meta(paths: &JobPaths) -> io::Result<Meta> {
    let text = fs::read_to_string(paths.meta())?;
    serde_json::from_str(&text).map_err(|error| io::Error::other(error.to_string()))
}

/// Read the facts of the state table (SPEC §3.19.4c): the parsed `status`, the lock probe,
/// and the job's age from meta.json against `now_ms`.
pub fn read_facts(paths: &JobPaths, now_ms: u64) -> io::Result<Facts> {
    let meta = read_meta(paths)?;
    let status = match fs::read_to_string(paths.status()) {
        Ok(text) => state::parse_status(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let lock = lock::probe(&paths.lock())?;
    let age = Duration::from_millis(now_ms.saturating_sub(meta.start_ms));
    Ok(Facts { status, lock, age })
}

/// The job's state, straight from disk.
pub fn state_of(paths: &JobPaths, now_ms: u64) -> io::Result<JobState> {
    Ok(state::job_state(read_facts(paths, now_ms)?))
}

/// Write `status` as the wrapper's last act (SPEC §3.19.4b): a temporary file, then a
/// rename. A second write is refused: the status is written once.
pub fn write_status(paths: &JobPaths, status: Status) -> io::Result<()> {
    if paths.status().exists() {
        return Err(io::Error::other("status is already written"));
    }
    let temp = paths
        .folder
        .join(format!("status.tmp.{}", std::process::id()));
    write_private_new(&temp, &format!("{}\n", status.file_text()))?;
    fs::rename(&temp, paths.status())
}

/// Record the wrapper's pid, for `kill` only (never a state fact).
pub fn write_pid(paths: &JobPaths, pid: u32) -> io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(paths.pid())?;
    writeln!(file, "{pid}")
}

/// The recorded wrapper pid, when the folder carries one.
pub fn read_pid(paths: &JobPaths) -> Option<u32> {
    let text = fs::read_to_string(paths.pid()).ok()?;
    text.trim().parse().ok()
}

/// List the jobs under `root`, oldest id first. Folders that cannot be read are skipped;
/// non-job entries (like `.spawn.lock`) never show up. A missing root lists nothing: a
/// fresh install has no jobs.
pub fn list_jobs(root: &Path, now_ms: u64) -> io::Result<Vec<JobRow>> {
    let mut ids: Vec<u64> = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        if let Some(id) = numeric_name(&entry?.file_name().to_string_lossy()) {
            ids.push(id);
        }
    }
    ids.sort();
    let mut rows = Vec::new();
    for id in ids {
        let paths = JobPaths::new(root, id);
        let Ok(meta) = read_meta(&paths) else {
            continue;
        };
        let state = state_of(&paths, now_ms).unwrap_or(JobState::Lost);
        rows.push(JobRow {
            id,
            state,
            harness: meta.harness,
            age: Duration::from_millis(now_ms.saturating_sub(meta.start_ms)),
        });
    }
    Ok(rows)
}

/// Delete finished jobs older than [`PRUNE_AGE`] (SPEC §3.19.7). Running and pending jobs
/// are never deleted, and a folder that cannot be classified is left alone. Returns the
/// removed ids.
pub fn prune(root: &Path, now_ms: u64) -> io::Result<Vec<u64>> {
    let mut removed = Vec::new();
    for row in list_jobs(root, now_ms)? {
        let finished = matches!(row.state, JobState::Done(_) | JobState::Failed(_));
        if finished && row.age > PRUNE_AGE {
            let paths = JobPaths::new(root, row.id);
            if fs::remove_dir_all(&paths.folder).is_ok() {
                removed.push(row.id);
            }
        }
    }
    Ok(removed)
}

/// What `kill` did: signalled the wrapper, or the reason it could not.
pub enum KillOutcome {
    /// SIGTERM went to the wrapper, which forwards it to the harness's process group.
    Signalled { pid: u32 },
    /// The job exists but is not running: nothing to end.
    NotRunning { state: JobState },
    /// No job folder carries this id.
    NoSuchJob,
}

/// End a running job (SPEC §3.19.1c): SIGTERM to the wrapper recorded in the `pid` file.
/// The wrapper's handler forwards the signal to the harness's process group and exits
/// without a status, so the job reads as lost (SPEC §3.19.4c, §3.19.4d).
pub fn kill(root: &Path, id: u64) -> Result<KillOutcome, String> {
    let paths = JobPaths::new(root, id);
    if !paths.folder.is_dir() {
        return Ok(KillOutcome::NoSuchJob);
    }
    let state = state_of(&paths, now_ms()).map_err(|error| error.to_string())?;
    if !matches!(state, JobState::Running) {
        return Ok(KillOutcome::NotRunning { state });
    }
    let Some(pid) = read_pid(&paths) else {
        return Err(format!(
            "job {id} runs but records no wrapper pid; end it by closing its tab"
        ));
    };
    // SAFETY: kill(2) sends SIGTERM; a stale pid (never reused while the lock is held,
    // yet possible) only fails the call and is reported.
    let sent = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    if sent != 0 {
        return Err(format!(
            "cannot signal the wrapper of job {id} (pid {pid}): {}",
            io::Error::last_os_error()
        ));
    }
    Ok(KillOutcome::Signalled { pid })
}

/// A compact age for `jobs` output: whole seconds, minutes, hours or days.
pub fn format_age(age: Duration) -> String {
    let seconds = age.as_secs();
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 24 * 3600 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / (24 * 3600))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::state::LockFact;
    use std::os::unix::fs::PermissionsExt;

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn job(root: &Path, task: &str) -> (u64, JobPaths) {
        create_job(
            root,
            NewJob {
                harness: "test",
                cwd: "/tmp",
                parent_tab: Some("tab-9"),
                task,
            },
        )
        .unwrap()
    }

    #[test]
    fn ids_start_at_one_and_climb_by_claimed_folders() {
        let root = root();
        let (first, _) = job(root.path(), "one");
        let (second, _) = job(root.path(), "two");
        assert_eq!((first, second), (1, 2));
    }

    #[test]
    fn a_taken_id_is_retried_not_shared() {
        let root = root();
        let dir = root.path().join("1");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let (id, _) = job(root.path(), "task");
        assert_eq!(id, 2);
    }

    #[test]
    fn non_job_entries_never_collide_with_ids() {
        let root = root();
        fs::write(root.path().join(".spawn.lock"), b"").unwrap();
        fs::write(root.path().join("notes"), b"").unwrap();
        let (id, _) = job(root.path(), "task");
        assert_eq!(id, 1);
    }

    #[test]
    fn files_are_owner_only_and_the_meta_round_trips() {
        let root = root();
        let (id, paths) = job(root.path(), "the task");
        assert_eq!(
            fs::symlink_metadata(&paths.folder)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );
        for path in [paths.task(), paths.meta()] {
            assert_eq!(
                fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o7777,
                0o600,
                "{}",
                path.display()
            );
        }
        assert_eq!(fs::read_to_string(paths.task()).unwrap(), "the task");
        let meta = read_meta(&paths).unwrap();
        assert_eq!(
            meta,
            Meta {
                version: 1,
                harness: "test".into(),
                cwd: "/tmp".into(),
                parent_tab: Some("tab-9".into()),
                start_ms: meta.start_ms,
            }
        );
        assert!(meta.start_ms <= now_ms());
        assert_eq!(paths.id(), Some(id));
    }

    #[test]
    fn an_oversize_task_is_refused() {
        let root = root();
        let task = "x".repeat(MAX_TASK_BYTES + 1);
        let error = create_job(
            root.path(),
            NewJob {
                harness: "test",
                cwd: "/tmp",
                parent_tab: None,
                task: &task,
            },
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("limit is"), "{error}");
    }

    #[test]
    fn a_task_of_exactly_the_limit_is_accepted() {
        let root = root();
        let task = "x".repeat(MAX_TASK_BYTES);
        create_job(
            root.path(),
            NewJob {
                harness: "test",
                cwd: "/tmp",
                parent_tab: None,
                task: &task,
            },
        )
        .unwrap();
    }

    #[test]
    fn status_is_written_once_through_a_rename() {
        let root = root();
        let (_, paths) = job(root.path(), "t");
        write_status(&paths, Status::Failed(3)).unwrap();
        assert_eq!(fs::read_to_string(paths.status()).unwrap(), "failed 3\n");
        assert_eq!(
            fs::symlink_metadata(paths.status())
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o600
        );
        let second = write_status(&paths, Status::Done(0));
        assert!(second.is_err(), "status must be written exactly once");
        assert_eq!(state_of(&paths, now_ms()).unwrap(), JobState::Failed(3));
    }

    #[test]
    fn facts_come_from_disk() {
        let root = root();
        let (_, paths) = job(root.path(), "t");
        // Young, never taken: pending.
        assert_eq!(state_of(&paths, now_ms()).unwrap(), JobState::Pending);
        // Far in the future, still never taken: lost by the grace rule.
        let later = now_ms() + 60_000;
        assert_eq!(state_of(&paths, later).unwrap(), JobState::Lost);
        // A held lock, same old age: running.
        let _guard = lock::JobLock::take(&paths.lock()).unwrap().unwrap();
        assert_eq!(state_of(&paths, later).unwrap(), JobState::Running);
        let facts = read_facts(&paths, later).unwrap();
        assert_eq!(facts.lock, LockFact::Held);
        assert_eq!(facts.status, None);
    }

    #[test]
    fn a_taken_lock_that_nobody_holds_any_more_means_lost() {
        let root = root();
        let (_, paths) = job(root.path(), "t");
        {
            let _guard = lock::JobLock::take(&paths.lock()).unwrap().unwrap();
        }
        assert_eq!(state_of(&paths, now_ms()).unwrap(), JobState::Lost);
    }

    #[test]
    fn fifty_concurrent_creates_give_fifty_distinct_ids() {
        let root = root();
        let root_path = root.path().to_path_buf();
        let ids: Vec<u64> = (0..50)
            .map(|_| {
                let root_path = root_path.clone();
                std::thread::spawn(move || {
                    create_job(
                        &root_path,
                        NewJob {
                            harness: "test",
                            cwd: "/tmp",
                            parent_tab: None,
                            task: "t",
                        },
                    )
                    .unwrap()
                    .0
                })
            })
            .map(|handle| handle.join().unwrap())
            .collect();
        let mut distinct = ids.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 50, "ids: {ids:?}");
        assert_eq!(*distinct.last().unwrap(), 50);
    }

    #[test]
    fn the_pid_file_round_trips() {
        let root = root();
        let (_, paths) = job(root.path(), "t");
        assert_eq!(read_pid(&paths), None);
        write_pid(&paths, 4242).unwrap();
        write_pid(&paths, 4243).unwrap();
        assert_eq!(read_pid(&paths), Some(4243));
    }

    #[test]
    fn prune_removes_only_old_finished_jobs() {
        let root = root();
        let past = now_ms() - 8 * 24 * 3600 * 1000;
        // Old and finished: removed.
        let (_, gone) = job(root.path(), "old done");
        write_status(&gone, Status::Done(0)).unwrap();
        age_meta(&gone, past);
        // Old but running: kept.
        let (_, running) = job(root.path(), "old running");
        let _guard = lock::JobLock::take(&running.lock()).unwrap().unwrap();
        age_meta(&running, past);
        // Old but pending: kept.
        let (_, pending) = job(root.path(), "old pending");
        age_meta(&pending, past);
        // Old but lost: kept (it is neither finished nor running).
        let (_, lost) = job(root.path(), "old lost");
        fs::write(lost.lock(), b"").unwrap();
        age_meta(&lost, past);
        // Recent and finished: kept.
        let (_, recent) = job(root.path(), "recent done");
        write_status(&recent, Status::Done(0)).unwrap();

        let removed = prune(root.path(), now_ms()).unwrap();
        assert_eq!(removed, vec![1]);
        assert!(!gone.folder.exists());
        for kept in [&running, &pending, &lost, &recent] {
            assert!(kept.folder.exists(), "{}", kept.folder.display());
        }
        // A folder with no meta is never touched.
        fs::create_dir(root.path().join("99")).unwrap();
        prune(root.path(), now_ms()).unwrap();
        assert!(root.path().join("99").exists());
    }

    /// Rewind a job's meta start time to `start_ms`, as an old job would carry it.
    fn age_meta(paths: &JobPaths, start_ms: u64) {
        let mut meta = read_meta(paths).unwrap();
        meta.start_ms = start_ms;
        fs::write(paths.meta(), serde_json::to_string(&meta).unwrap()).unwrap();
    }

    #[test]
    fn list_jobs_orders_by_id_and_carries_harness_and_age() {
        let root = root();
        let before = now_ms();
        job(root.path(), "a");
        let (_, second) = job(root.path(), "b");
        write_status(&second, Status::Done(0)).unwrap();
        // age = the fake now - the meta start time, which sits between `before` and now.
        let rows = list_jobs(root.path(), before + 2500).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, 1);
        assert_eq!(rows[0].state, JobState::Pending);
        assert_eq!(rows[0].harness, "test");
        assert!(
            rows[0].age >= Duration::from_millis(2400),
            "{:?}",
            rows[0].age
        );
        assert!(
            rows[0].age <= Duration::from_millis(2500),
            "{:?}",
            rows[0].age
        );
        assert_eq!(rows[1].state, JobState::Done(0));
    }

    #[test]
    fn a_folder_without_meta_is_skipped_by_the_listing() {
        let root = root();
        fs::create_dir(root.path().join("7")).unwrap();
        let rows = list_jobs(root.path(), now_ms()).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn kill_reports_what_it_found() {
        let root = root();
        let (_, quiet) = job(root.path(), "t");
        assert!(matches!(
            kill(root.path(), 99).unwrap(),
            KillOutcome::NoSuchJob
        ));
        assert!(matches!(
            kill(root.path(), quiet.id().unwrap()).unwrap(),
            KillOutcome::NotRunning {
                state: JobState::Pending
            }
        ));
    }

    #[test]
    fn ages_read_compactly() {
        assert_eq!(format_age(Duration::from_secs(0)), "0s");
        assert_eq!(format_age(Duration::from_secs(59)), "59s");
        assert_eq!(format_age(Duration::from_secs(60)), "1m");
        assert_eq!(format_age(Duration::from_secs(3600)), "1h");
        assert_eq!(format_age(Duration::from_secs(25 * 3600)), "1d");
    }
}
