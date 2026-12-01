//! Pure job-state computation (SPEC §3.19.4c): state is derived from facts on disk, never
//! stored. Every row of the table lives in [`job_state`]; the wrapper only writes `status`,
//! and the lock file's existence is the durable "a wrapper held the lock at least once" fact.

use std::time::Duration;

/// How long a job with no `status` and a lock nobody ever took stays `pending` before its
/// missing wrapper is declared `lost` (SPEC §3.19.4c).
pub const PENDING_GRACE: Duration = Duration::from_secs(30);

/// What a `status` file says: the harness's exit code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Done(i32),
    Failed(i32),
}

impl Status {
    /// The word and exit code written to the `status` file: `done <exit>` / `failed <exit>`.
    pub fn file_text(self) -> String {
        match self {
            Status::Done(exit) => format!("done {exit}"),
            Status::Failed(exit) => format!("failed {exit}"),
        }
    }

    /// The exit code a finished job reports to `wait`. A lost job has none; it prints -1.
    pub fn exit(self) -> i32 {
        match self {
            Status::Done(exit) | Status::Failed(exit) => exit,
        }
    }
}

/// What the job's `lock` says right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockFact {
    /// A process holds the exclusive lock: the wrapper is alive.
    Held,
    /// Nobody holds it. `ever_taken` is durable: the file only exists because a wrapper
    /// created it when it took the lock, so a dead wrapper is still detected (SPEC §3.19.4c).
    Free { ever_taken: bool },
}

/// Everything the state depends on, so [`job_state`] stays a pure function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Parsed `status` file, if there is one.
    pub status: Option<Status>,
    /// The lock's current fact.
    pub lock: LockFact,
    /// Time since the job was created (meta.json start time).
    pub age: Duration,
}

/// The computed state of a job (the table in SPEC §3.19.4c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Pending,
    Running,
    Done(i32),
    Failed(i32),
    Lost,
}

impl JobState {
    /// The short name used in `jobs` output and `wait` results.
    pub fn name(self) -> &'static str {
        match self {
            JobState::Pending => "pending",
            JobState::Running => "running",
            JobState::Done(_) => "done",
            JobState::Failed(_) => "failed",
            JobState::Lost => "lost",
        }
    }

    /// `wait` may return: the job reached an end state.
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            JobState::Done(_) | JobState::Failed(_) | JobState::Lost
        )
    }

    /// The job is running or about to run: it counts towards the cap (SPEC §3.19.5).
    pub fn is_active(self) -> bool {
        matches!(self, JobState::Pending | JobState::Running)
    }
}

/// The state table of SPEC §3.19.4c, exactly:
/// `status` exists -> finished, done or failed from its content; no `status` and the lock
/// held -> running; no `status`, lock free and never taken -> pending, `lost` once the job
/// is older than [`PENDING_GRACE`]; no `status`, lock free and taken -> lost.
pub fn job_state(facts: Facts) -> JobState {
    if let Some(status) = facts.status {
        return match status {
            Status::Done(exit) => JobState::Done(exit),
            Status::Failed(exit) => JobState::Failed(exit),
        };
    }
    match facts.lock {
        LockFact::Held => JobState::Running,
        LockFact::Free { ever_taken: true } => JobState::Lost,
        LockFact::Free { ever_taken: false } if facts.age > PENDING_GRACE => JobState::Lost,
        LockFact::Free { ever_taken: false } => JobState::Pending,
    }
}

/// Parse a `status` file's text: `done <exit>` or `failed <exit>`, tolerating a missing exit
/// as 0. Anything else reads as no status (only `store::write_status` ever writes one).
pub fn parse_status(text: &str) -> Option<Status> {
    let mut words = text.split_whitespace();
    let kind = words.next()?;
    let exit = words
        .next()
        .and_then(|word| word.parse::<i32>().ok())
        .unwrap_or(0);
    match kind {
        "done" => Some(Status::Done(exit)),
        "failed" => Some(Status::Failed(exit)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(status: Option<Status>, lock: LockFact, age: Duration) -> Facts {
        Facts { status, lock, age }
    }

    fn free(ever_taken: bool) -> LockFact {
        LockFact::Free { ever_taken }
    }

    const TINY: Duration = Duration::from_secs(1);
    const OVER: Duration = Duration::from_secs(31);

    #[test]
    fn a_status_file_decides_done_regardless_of_lock_or_age() {
        let job = facts(Some(Status::Done(0)), LockFact::Held, TINY);
        assert_eq!(job_state(job), JobState::Done(0));
        let job = facts(Some(Status::Done(7)), free(true), OVER);
        assert_eq!(job_state(job), JobState::Done(7));
        let job = facts(Some(Status::Done(7)), free(false), TINY);
        assert_eq!(job_state(job), JobState::Done(7));
    }

    #[test]
    fn a_status_file_decides_failed_regardless_of_lock_or_age() {
        let job = facts(Some(Status::Failed(3)), LockFact::Held, TINY);
        assert_eq!(job_state(job), JobState::Failed(3));
        let job = facts(Some(Status::Failed(3)), free(true), OVER);
        assert_eq!(job_state(job), JobState::Failed(3));
    }

    #[test]
    fn a_held_lock_is_running_at_any_age() {
        let young = facts(None, LockFact::Held, TINY);
        assert_eq!(job_state(young), JobState::Running);
        let old = facts(None, LockFact::Held, Duration::from_secs(4000));
        assert_eq!(job_state(old), JobState::Running);
    }

    #[test]
    fn an_untaken_free_lock_is_pending_inside_the_grace() {
        let fresh = facts(None, free(false), Duration::ZERO);
        assert_eq!(job_state(fresh), JobState::Pending);
        let just_before = facts(None, free(false), PENDING_GRACE - Duration::from_millis(1));
        assert_eq!(job_state(just_before), JobState::Pending);
    }

    #[test]
    fn the_grace_boundary_is_strictly_older_than() {
        let at = facts(None, free(false), PENDING_GRACE);
        assert_eq!(job_state(at), JobState::Pending);
        let past = facts(None, free(false), PENDING_GRACE + Duration::from_millis(1));
        assert_eq!(job_state(past), JobState::Lost);
    }

    #[test]
    fn a_taken_free_lock_is_lost_at_any_age() {
        let young = facts(None, free(true), TINY);
        assert_eq!(job_state(young), JobState::Lost);
        let old = facts(None, free(true), OVER);
        assert_eq!(job_state(old), JobState::Lost);
    }

    #[test]
    fn the_grace_is_thirty_seconds() {
        assert_eq!(PENDING_GRACE, Duration::from_secs(30));
    }

    #[test]
    fn state_names_are_the_words_the_cli_prints() {
        assert_eq!(JobState::Pending.name(), "pending");
        assert_eq!(JobState::Running.name(), "running");
        assert_eq!(JobState::Done(0).name(), "done");
        assert_eq!(JobState::Failed(2).name(), "failed");
        assert_eq!(JobState::Lost.name(), "lost");
    }

    #[test]
    fn only_ended_states_count_as_finished() {
        assert!(!JobState::Pending.is_finished());
        assert!(!JobState::Running.is_finished());
        assert!(JobState::Done(0).is_finished());
        assert!(JobState::Failed(2).is_finished());
        assert!(JobState::Lost.is_finished());
    }

    #[test]
    fn only_pending_and_running_count_towards_the_cap() {
        assert!(JobState::Pending.is_active());
        assert!(JobState::Running.is_active());
        assert!(!JobState::Done(0).is_active());
        assert!(!JobState::Failed(2).is_active());
        assert!(!JobState::Lost.is_active());
    }

    #[test]
    fn status_text_round_trips() {
        assert_eq!(parse_status("done 0"), Some(Status::Done(0)));
        assert_eq!(parse_status("failed 3\n"), Some(Status::Failed(3)));
        assert_eq!(Status::Done(5).file_text(), "done 5");
        assert_eq!(Status::Failed(143).file_text(), "failed 143");
    }

    #[test]
    fn a_broken_status_file_is_no_status() {
        assert_eq!(parse_status(""), None);
        assert_eq!(parse_status("banana 1"), None);
        assert_eq!(parse_status("done"), Some(Status::Done(0)));
        assert_eq!(parse_status("done later"), Some(Status::Done(0)));
    }
}
