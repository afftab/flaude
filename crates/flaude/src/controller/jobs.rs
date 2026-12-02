//! Worker jobs in the app (SPEC §3.19.6, §3.19.7): the sidebar state of a worker tab and
//! the launch-time prune.
//!
//! A worker is an ordinary spawned tab whose `tab.new` run text names its job
//! (`flaude-ctl run-job <id>`, what `flaude-ctl spawn` sends, SPEC §3.19.4a); the id is
//! stored on the tab in `TabStore`, the single source of truth. The app learns the job's
//! state only from its folder: `flaude-ctl`'s pure `job_state` computes it from the
//! `status` file, the lock probe and meta.json's start time, and the jobs root is watched
//! with the same FSEvents machinery as the config files (debounced one-shot on the main
//! queue, no polling timer). The lock probe runs when a job's tab is first seen, when the
//! watcher reports a change, and once when the tab's pty reports that a child ended — the
//! moments a state change can happen. Running shows the working ring, Done the finished
//! mark, Failed and Lost the failed badge (SPEC §3.19.6).

use super::{Controller, with_controller};
use crate::notify::NotificationKind;
use crate::tabs::TabId;
use crate::watch::{self, JOBS_PENDING};
use flaude_ctl::jobs::harness;
use flaude_ctl::jobs::root::ensure_jobs_root;
use flaude_ctl::jobs::state::{self, JobState};
use flaude_ctl::jobs::store::{self, JobPaths};
use flaude_proto::AgentKind;
use std::path::PathBuf;

/// The job id a `tab.new` run text carries (SPEC §3.19.4a): exactly
/// `flaude-ctl run-job <id>`, what `flaude-ctl spawn` asks the app to open. Anything else
/// is an ordinary `--run` tab.
pub fn job_id_from_run(run: Option<&str>) -> Option<u64> {
    let words: Vec<&str> = run?.split_whitespace().collect();
    if words.len() != 3 || words[0] != "flaude-ctl" || words[1] != "run-job" {
        return None;
    }
    words[2].parse().ok()
}

/// The jobs root of this launch: `$FLAUDE_JOBS_DIR`, else under the app's Application
/// Support (the same rule `flaude-ctl` applies, SPEC §3.19.3).
fn jobs_root() -> Option<PathBuf> {
    flaude_ctl::jobs::root::jobs_root().ok()
}

/// Boot (SPEC §3.19.7): delete finished jobs older than seven days once, off the main
/// thread — the scan can touch many folders — then start watching the jobs root (§3.19.6).
pub fn start_jobs(controller: &Controller) {
    let spawned = std::thread::Builder::new()
        .name("flaude-jobs-prune".into())
        .spawn(prune_finished_jobs);
    if let Err(error) = spawned {
        tracing::warn!("cannot start the jobs prune: {error}");
    }
    controller.restart_job_watch();
}

/// The boot prune itself: the thread body. A jobs directory that cannot be used is a log
/// line, never a failed launch (a fresh install has no jobs yet).
fn prune_finished_jobs() {
    let root = match ensure_jobs_root() {
        Ok(root) => root,
        Err(error) => {
            tracing::info!("no jobs directory to prune: {error}");
            return;
        }
    };
    match store::prune(&root, store::now_ms()) {
        Ok(removed) if !removed.is_empty() => {
            tracing::info!("pruned finished jobs {removed:?}");
        }
        Ok(_) => {}
        Err(error) => tracing::warn!("cannot prune the jobs directory: {error}"),
    }
}

/// Called by the file watcher (main thread, debounced, SPEC §3.19.6).
fn jobs_changed() {
    with_controller(|controller| controller.jobs_folder_changed());
}

impl Controller {
    /// Re-watch the jobs root and every live worker tab's `status` file. Restarted when a
    /// worker tab appears, the way the config watcher restarts on a config change: the
    /// watched set is decided once per start.
    pub(crate) fn restart_job_watch(&self) {
        let mut files: Vec<PathBuf> = jobs_root().into_iter().collect();
        let status_files: Vec<PathBuf> = self
            .store
            .read(|store| {
                store
                    .tabs()
                    .iter()
                    .filter_map(|tab| tab.job.map(|job| (tab.id, job)))
                    .collect::<Vec<(TabId, u64)>>()
            })
            .into_iter()
            .filter_map(|(_, job)| jobs_root().map(|root| JobPaths::new(&root, job).status()))
            .collect();
        files.extend(status_files);
        let watcher = watch::start_files(files, jobs_changed, &JOBS_PENDING);
        *self.job_watcher.borrow_mut() = watcher;
    }

    /// The watcher reported a change somewhere under the jobs root: recompute every live
    /// worker tab's state from its folder (SPEC §3.19.4c — the state is derived, never
    /// stored).
    pub(crate) fn jobs_folder_changed(&self) {
        let workers: Vec<(TabId, u64)> = self.store.read(|store| {
            store
                .tabs()
                .iter()
                .filter_map(|tab| tab.job.map(|job| (tab.id, job)))
                .collect()
        });
        for (id, job) in workers {
            self.refresh_job(id, job);
        }
    }

    /// A worker tab was opened: probe its job at once, so an already-ended job shows its
    /// mark immediately, and cover its `status` file with the watcher (SPEC §3.19.6).
    pub(crate) fn job_seen(&self, id: TabId, job: u64) {
        self.refresh_job(id, job);
        self.apply_job_mark(id, job);
        self.restart_job_watch();
    }

    /// Give a worker tab the mark of its harness (SPEC §3.19.12). Detection cannot do it: the
    /// tab's foreground process is the `run-job` wrapper, the harness runs in its own group.
    /// A tab that already has an agent kind (hooks got there first) keeps it.
    fn apply_job_mark(&self, id: TabId, job: u64) {
        let Some(kind) = read_job_kind(job) else {
            return;
        };
        self.store.update(|store| {
            let Some(mut agent) = store.get(id).map(|tab| tab.agent.clone()) else {
                return;
            };
            if agent.kind != AgentKind::Shell {
                return;
            }
            agent.kind = kind;
            store.set_agent(id, agent);
        });
    }

    /// The tab's pty reported a child ended (a finished command, or the shell itself
    /// exited): the wrapper may have died without writing `status`, so probe the lock once
    /// — the `lost` case of SPEC §3.19.4c. No timer involved.
    pub(crate) fn job_child_ended(&self, id: TabId) {
        let job = self
            .store
            .read(|store| store.get(id).and_then(|tab| tab.job));
        if let Some(job) = job {
            self.refresh_job(id, job);
        }
    }

    /// Read the job's state from its folder and publish it on the tab. The transition from
    /// an active state to an ended one may post a notification (SPEC §7.7.2).
    fn refresh_job(&self, id: TabId, job: u64) {
        let Some(next) = read_job_state(job) else {
            return;
        };
        let previous = self.store.update(|store| store.set_job_state(id, next));
        if let Some(previous) = previous {
            self.notify_job_transition(id, previous, next);
        }
    }

    /// A worker finished or went missing while the app showed it running: reuse the
    /// existing notification path (SPEC §7.7.2) — same rule, same settings, no new ones.
    fn notify_job_transition(&self, id: TabId, before: JobState, after: JobState) {
        let Some((kind, body)) = job_notification(before, after) else {
            return;
        };
        let title = self
            .store
            .read(|store| store.get(id).map(|tab| tab.title().to_string()))
            .unwrap_or_default();
        self.post_notification(id, Some(kind), &title, body);
    }
}

/// The notification an active-to-ended job transition posts (SPEC §7.7.2): `Finished` for
/// a done worker, the needs-attention kind for a failed or lost one. `None` for every
/// other transition — no notification for the first sight of an already-ended job.
fn job_notification(before: JobState, after: JobState) -> Option<(NotificationKind, &'static str)> {
    if !matches!(before, JobState::Pending | JobState::Running) {
        return None;
    }
    match after {
        JobState::Done(_) => Some((NotificationKind::Finished, "Finished")),
        JobState::Failed(_) | JobState::Lost => {
            Some((NotificationKind::NeedsInput, "Worker needs attention"))
        }
        JobState::Pending | JobState::Running => None,
    }
}

/// The state of job `id`, straight from its folder, with `flaude-ctl`'s own state table
/// (SPEC §3.19.4c). A folder that cannot be read changes nothing: the last known state
/// stays on the tab.
fn read_job_state(job: u64) -> Option<JobState> {
    let root = jobs_root()?;
    let paths = JobPaths::new(&root, job);
    store::read_facts(&paths, store::now_ms())
        .ok()
        .map(state::job_state)
}

/// The agent a harness stands for: its own name when that is a known agent (`prime-agent`,
/// `claude`), else the program its `[workers]` command starts (`fast = "claude -p {prompt}"`).
/// `None` keeps the plain shell glyph.
fn kind_for_harness(name: &str, template: Option<&str>) -> Option<AgentKind> {
    let known = |kind: &AgentKind| !matches!(kind, AgentKind::Shell | AgentKind::Other);
    if let Some(kind) = flaude_proto::status::kind_from_name(name).filter(known) {
        return Some(kind);
    }
    let program = template?.split_whitespace().next()?;
    crate::agent_detect::classify("", program, &[]).filter(known)
}

/// The raw event feed of job `job` (SPEC §3.19.13), whether or not the file exists yet.
pub(crate) fn job_events_path(job: u64) -> Option<PathBuf> {
    Some(JobPaths::new(&jobs_root()?, job).events())
}

/// Whether job `job`'s harness streams a live feed: its `[workers]` template says so.
pub(crate) fn job_streams(job: u64) -> bool {
    let Some(root) = jobs_root() else {
        return false;
    };
    let Ok(meta) = store::read_meta(&JobPaths::new(&root, job)) else {
        return false;
    };
    let table = harness::load(harness::config_path().as_deref());
    table
        .template(&meta.harness)
        .is_some_and(flaude_ctl::jobs::feed::is_prime_stream)
}

/// The mark kind of job `job`'s harness, from its `meta.json` and the `[workers]` table.
fn read_job_kind(job: u64) -> Option<AgentKind> {
    let root = jobs_root()?;
    let meta = store::read_meta(&JobPaths::new(&root, job)).ok()?;
    let table = harness::load(harness::config_path().as_deref());
    kind_for_harness(&meta.harness, table.template(&meta.harness))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_harness_takes_its_agents_mark_by_name_or_by_command() {
        assert_eq!(
            kind_for_harness("prime-agent", None),
            Some(AgentKind::PrimeAgent)
        );
        assert_eq!(
            kind_for_harness("fast", Some("claude -p {prompt}")),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            kind_for_harness("x", Some("/opt/bin/codex exec {prompt}")),
            Some(AgentKind::Codex)
        );
        assert_eq!(kind_for_harness("echo", Some("echo {prompt}")), None);
        assert_eq!(kind_for_harness("other", None), None);
        assert_eq!(kind_for_harness("shell", None), None);
    }

    #[test]
    fn a_spawn_run_text_names_the_job() {
        assert_eq!(job_id_from_run(Some("flaude-ctl run-job 1")), Some(1));
        assert_eq!(job_id_from_run(Some("flaude-ctl run-job 42")), Some(42));
    }

    #[test]
    fn any_other_run_text_is_no_job() {
        assert_eq!(job_id_from_run(None), None);
        assert_eq!(job_id_from_run(Some("")), None);
        assert_eq!(job_id_from_run(Some("claude --model sonnet")), None);
        assert_eq!(job_id_from_run(Some("flaude-ctl statusline")), None);
        assert_eq!(job_id_from_run(Some("flaude-ctl run-job")), None);
        assert_eq!(job_id_from_run(Some("flaude-ctl run-job x")), None);
        assert_eq!(job_id_from_run(Some("flaude-ctl run-job -1")), None);
    }

    #[test]
    fn extra_arguments_are_not_a_spawn_request() {
        // `spawn` sends exactly three words; a hand-typed longer command is not one.
        assert_eq!(
            job_id_from_run(Some("flaude-ctl run-job 3 --cwd /tmp")),
            None
        );
    }

    #[test]
    fn an_active_worker_ending_notifies_once() {
        let (kind, body) = job_notification(JobState::Running, JobState::Done(0)).unwrap();
        assert_eq!(kind, NotificationKind::Finished);
        assert_eq!(body, "Finished");
        let (kind, _) = job_notification(JobState::Running, JobState::Failed(2)).unwrap();
        assert_eq!(kind, NotificationKind::NeedsInput);
        let (kind, _) = job_notification(JobState::Pending, JobState::Lost).unwrap();
        assert_eq!(kind, NotificationKind::NeedsInput);
    }

    #[test]
    fn other_transitions_never_notify() {
        // The first sight of an already-ended job is not news.
        assert!(job_notification(JobState::Running, JobState::Running).is_none());
        assert!(job_notification(JobState::Done(0), JobState::Done(0)).is_none());
        assert!(job_notification(JobState::Lost, JobState::Lost).is_none());
        assert!(job_notification(JobState::Running, JobState::Pending).is_none());
        assert!(job_notification(JobState::Lost, JobState::Done(0)).is_none());
    }
}
