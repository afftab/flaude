//! The sub-agent viewer's controller side (SPEC §3.18): a click on a sub-agent row opens its
//! transcript in the panel beside the terminal. The file is found from the paths the hooks
//! named, read only while the panel is open (the last few megabytes at most), shown, and
//! followed live through a directory watch (FSEvents, no polling). Nothing read is kept after
//! the panel closes, logged or sent anywhere.

use super::{Controller, platform::defer, with_controller};
use crate::subagent_view::{self, transcript};
use crate::tabs::{SubAgentInfo, TabId};
use crate::watch::{self, FileWatcher};
use flaude_proto::AgentPhase;
use std::path::{Path, PathBuf};

/// Which sub-agent the panel shows, and what is known about where its file is.
pub struct ViewerState {
    tab: TabId,
    /// `Some` when the panel shows a worker's live feed (SPEC §3.19.13) instead of a
    /// sub-agent's transcript.
    job: Option<u64>,
    agent_id: String,
    /// What the row said last (the row may disappear while the panel stays open).
    kind: Option<String>,
    phase: Option<AgentPhase>,
    session_transcript: Option<String>,
    agent_transcript: Option<String>,
    /// The directory being watched, so a refresh does not restart an unchanged watch.
    watched: Option<PathBuf>,
    _watcher: Option<FileWatcher>,
}

impl ViewerState {
    /// Take in what the store says now: the session's transcript path, and the agent's row if
    /// it still exists. A row that is gone means the agent finished and was removed (SPEC
    /// §3.9.3), so what was learnt before stays and the phase becomes `Done`.
    fn learn(&mut self, session: Option<String>, child: Option<SubAgentInfo>) {
        self.session_transcript = session.or(self.session_transcript.take());
        let Some(child) = child else {
            self.phase = Some(AgentPhase::Done);
            return;
        };
        self.kind = child.kind.or(self.kind.take());
        self.phase = Some(child.phase);
        self.agent_transcript = child.transcript.or(self.agent_transcript.take());
    }
}

/// The panel's heading: the agent type and whether it is still running.
fn heading(kind: Option<&str>, phase: Option<AgentPhase>) -> String {
    let name = kind.filter(|kind| !kind.is_empty()).unwrap_or("Sub-agent");
    match phase {
        Some(AgentPhase::Done) | None => format!("{name} · finished"),
        Some(AgentPhase::NeedsInput) => format!("{name} · waiting for you"),
        Some(AgentPhase::Working | AgentPhase::Idle) => format!("{name} · running"),
    }
}

/// What to say when there is no file to read.
fn missing_notice(session_known: bool) -> &'static str {
    if session_known {
        "Waiting for this agent's transcript to appear…"
    } else {
        "Claude Code has not said where this agent's transcript is. Start a new Claude \
         session in this tab (its hooks report the location) and run a sub-agent again."
    }
}

/// The directory to watch for the agent's file: the one its explicit path sits in, else the
/// session's `subagents/` folder.
fn watch_target(session: Option<&str>, explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Path::new(path).parent().map(Path::to_path_buf);
    }
    Some(Path::new(session?).with_extension("").join("subagents"))
}

/// The panel's content for the current file state: entries when the file reads, else a notice.
fn document(file: Option<&Path>, session_known: bool) -> Vec<subagent_view::Span> {
    let Some(file) = file else {
        return subagent_view::notice(missing_notice(session_known));
    };
    match transcript::read_tail(file) {
        Ok(text) => {
            let entries = transcript::parse(&text);
            if entries.is_empty() {
                subagent_view::notice("Nothing to show yet.")
            } else {
                subagent_view::render(&entries)
            }
        }
        Err(error) => subagent_view::notice(&format!("Cannot read the transcript: {error}")),
    }
}

/// The panel's heading and content for a worker's feed file: its entries, or a notice while
/// the harness has not written anything yet.
fn job_document(file: &Path) -> (String, Vec<subagent_view::Span>) {
    let heading = "Worker".to_string();
    match transcript::read_tail(file) {
        Ok(text) => {
            let entries = transcript::parse_feed(&text);
            if entries.is_empty() {
                (
                    heading,
                    subagent_view::notice("Waiting for the worker's first step…"),
                )
            } else {
                (heading, subagent_view::render(&entries))
            }
        }
        Err(_) => (
            heading,
            subagent_view::notice("Waiting for the worker to start…"),
        ),
    }
}

fn viewer_changed() {
    with_controller(|controller| controller.refresh_viewer());
}

impl Controller {
    /// Open the panel on sub-agent `index` of `tab` (a click on its row).
    pub fn open_subagent_viewer(&self, tab: TabId, index: usize) {
        let child: Option<SubAgentInfo> = self.store.read(|store| {
            store
                .get(tab)
                .and_then(|tab| tab.agent.subagents.get(index).cloned())
        });
        let Some(child) = child else {
            return;
        };
        *self.viewer.borrow_mut() = Some(ViewerState {
            tab,
            job: None,
            agent_id: child.id.clone(),
            kind: child.kind.clone(),
            phase: Some(child.phase),
            session_transcript: None,
            agent_transcript: child.transcript,
            watched: None,
            _watcher: None,
        });
        self.window.show_viewer();
        self.refresh_viewer();
    }

    /// Open the panel on the live feed of worker `job`, the job of `tab` (SPEC §3.19.13).
    pub fn open_job_viewer(&self, tab: TabId, job: u64) {
        let already = self
            .viewer
            .borrow()
            .as_ref()
            .is_some_and(|state| state.job == Some(job));
        if already {
            return;
        }
        *self.viewer.borrow_mut() = Some(ViewerState {
            tab,
            job: Some(job),
            agent_id: String::new(),
            kind: None,
            phase: None,
            session_transcript: None,
            agent_transcript: None,
            watched: None,
            _watcher: None,
        });
        self.window.show_viewer();
        self.refresh_viewer();
    }

    /// A tab came to the front: a worker whose harness streams shows its feed beside the
    /// terminal; a tab that is not such a worker closes a worker's feed (a sub-agent's
    /// transcript stays until its own ×).
    pub(crate) fn sync_job_viewer(&self, tab: TabId) {
        let job = self.store.read(|store| store.get(tab).and_then(|t| t.job));
        if let Some(job) = job.filter(|job| super::jobs::job_streams(*job)) {
            self.open_job_viewer(tab, job);
            return;
        }
        let showing_feed = self
            .viewer
            .borrow()
            .as_ref()
            .is_some_and(|state| state.job.is_some());
        if showing_feed {
            self.close_viewer();
        }
    }

    /// Close the panel and forget everything about what it showed.
    pub fn close_viewer(&self) {
        *self.viewer.borrow_mut() = None;
        self.window.viewer.set_content("", &[]);
        self.window.hide_viewer();
    }

    /// Whether the panel is showing a sub-agent of `tab`.
    pub(crate) fn viewing_tab(&self, tab: TabId) -> bool {
        self.viewer
            .borrow()
            .as_ref()
            .is_some_and(|state| state.tab == tab)
    }

    /// Re-read what the panel shows: the row's latest state, the file, and the watch.
    pub fn refresh_viewer(&self) {
        let job = self.viewer.borrow().as_ref().and_then(|state| state.job);
        if let Some(job) = job {
            self.refresh_job_viewer(job);
            return;
        }
        let Some((tab, agent_id)) = self
            .viewer
            .borrow()
            .as_ref()
            .map(|state| (state.tab, state.agent_id.clone()))
        else {
            return;
        };
        let known = self.store.read(|store| {
            store.get(tab).map(|tab| {
                let child = tab.agent.subagents.iter().find(|c| c.id == agent_id);
                (tab.agent.transcript.clone(), child.cloned())
            })
        });
        let (explicit, session, kind, phase) = {
            let mut guard = self.viewer.borrow_mut();
            let Some(state) = guard.as_mut() else {
                return;
            };
            if let Some((session, child)) = known {
                state.learn(session, child);
            }
            (
                state.agent_transcript.clone(),
                state.session_transcript.clone(),
                state.kind.clone(),
                state.phase,
            )
        };
        self.follow_file(session.as_deref(), explicit.as_deref());
        let file = transcript::locate(
            session.as_deref().map(Path::new),
            explicit.as_deref().map(Path::new),
            &agent_id,
        );
        let spans = document(file.as_deref(), session.is_some());
        self.window
            .viewer
            .set_content(&heading(kind.as_deref(), phase), &spans);
    }

    /// Redraw the panel from a worker's `events.jsonl`, and watch its folder.
    fn refresh_job_viewer(&self, job: u64) {
        let Some(file) = super::jobs::job_events_path(job) else {
            return;
        };
        let folder = file.parent().map(Path::to_path_buf);
        self.watch_folder(folder);
        let (heading_text, spans) = job_document(&file);
        let running = self.job_running(job);
        let title = if running {
            format!("{heading_text} · running")
        } else {
            format!("{heading_text} · finished")
        };
        self.window.viewer.set_content(&title, &spans);
    }

    /// Whether a worker tab for `job` still reads as pending or running.
    fn job_running(&self, job: u64) -> bool {
        use flaude_ctl::jobs::state::JobState;
        self.store.read(|store| {
            store
                .tabs()
                .iter()
                .find(|tab| tab.job == Some(job))
                .and_then(|tab| tab.job_state)
                .is_some_and(|state| matches!(state, JobState::Pending | JobState::Running))
        })
    }

    /// Watch `folder` for the open panel, once per directory.
    fn watch_folder(&self, folder: Option<PathBuf>) {
        let mut guard = self.viewer.borrow_mut();
        let Some(state) = guard.as_mut() else {
            return;
        };
        if state.watched == folder {
            return;
        }
        state._watcher = folder
            .clone()
            .and_then(|dir| watch::start_directory(dir, viewer_changed, &watch::VIEWER_PENDING));
        state.watched = folder;
    }

    /// Watch the directory the agent's file is (or will be) in, once per directory.
    fn follow_file(&self, session: Option<&str>, explicit: Option<&str>) {
        let target = watch_target(session, explicit);
        let mut guard = self.viewer.borrow_mut();
        let Some(state) = guard.as_mut() else {
            return;
        };
        if state.watched == target {
            return;
        }
        state._watcher = target
            .clone()
            .and_then(|dir| watch::start_directory(dir, viewer_changed, &watch::VIEWER_PENDING));
        state.watched = target;
    }
}

/// A click on a sub-agent row: its parent tab comes to the front and the panel opens on it.
pub fn ui_open_subagent(tab: TabId, index: usize) {
    with_controller(|controller| {
        controller.activate(tab);
        controller.open_subagent_viewer(tab, index);
    });
}

/// The panel's ×.
pub fn ui_close_viewer() {
    defer(|| with_controller(|controller| controller.close_viewer()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heading_names_the_agent_and_whether_it_still_runs() {
        assert_eq!(
            heading(Some("Explore"), Some(AgentPhase::Working)),
            "Explore · running"
        );
        assert_eq!(
            heading(Some("Plan"), Some(AgentPhase::Done)),
            "Plan · finished"
        );
        assert_eq!(
            heading(Some("Plan"), Some(AgentPhase::NeedsInput)),
            "Plan · waiting for you"
        );
        assert_eq!(heading(None, None), "Sub-agent · finished");
        assert_eq!(
            heading(Some(""), Some(AgentPhase::Working)),
            "Sub-agent · running"
        );
    }

    #[test]
    fn the_watch_follows_the_explicit_file_else_the_sessions_subagent_folder() {
        assert_eq!(
            watch_target(Some("/p/s1.jsonl"), None),
            Some(PathBuf::from("/p/s1/subagents"))
        );
        assert_eq!(
            watch_target(Some("/p/s1.jsonl"), Some("/q/subagents/agent-a1.jsonl")),
            Some(PathBuf::from("/q/subagents"))
        );
        assert_eq!(watch_target(None, None), None);
    }

    #[test]
    fn the_notice_depends_on_whether_the_session_path_is_known() {
        assert!(missing_notice(true).starts_with("Waiting"));
        assert!(missing_notice(false).contains("new Claude session"));
    }

    #[test]
    fn a_readable_file_renders_and_an_unreadable_one_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agent-a1.jsonl");
        std::fs::write(
            &file,
            r#"{"type":"user","message":{"role":"user","content":"Scan"}}"#,
        )
        .unwrap();
        let text = subagent_view::plain_text(&document(Some(&file), true));
        assert!(text.starts_with("TASK\nScan"), "{text}");
        std::fs::write(&file, "not a transcript").unwrap();
        assert_eq!(
            subagent_view::plain_text(&document(Some(&file), true)),
            "Nothing to show yet."
        );
        let gone = dir.path().join("gone.jsonl");
        assert!(subagent_view::plain_text(&document(Some(&gone), true)).starts_with("Cannot read"));
        assert!(subagent_view::plain_text(&document(None, true)).starts_with("Waiting"));
    }

    fn state() -> ViewerState {
        ViewerState {
            tab: TabId::new(),
            job: None,
            agent_id: "a1".into(),
            kind: Some("Explore".into()),
            phase: Some(AgentPhase::Working),
            session_transcript: None,
            agent_transcript: None,
            watched: None,
            _watcher: None,
        }
    }

    #[test]
    fn what_was_learnt_survives_the_row_disappearing() {
        let mut viewer = state();
        let row = SubAgentInfo {
            id: "a1".into(),
            kind: None,
            phase: AgentPhase::Working,
            last_tool: None,
            awaiting: None,
            transcript: Some("/p/s1/subagents/agent-a1.jsonl".into()),
        };
        viewer.learn(Some("/p/s1.jsonl".into()), Some(row));
        assert_eq!(
            viewer.kind.as_deref(),
            Some("Explore"),
            "a missing kind keeps the old one"
        );
        assert_eq!(
            viewer.agent_transcript.as_deref(),
            Some("/p/s1/subagents/agent-a1.jsonl")
        );
        // the agent finishes and its row is removed
        viewer.learn(None, None);
        assert_eq!(viewer.phase, Some(AgentPhase::Done));
        assert_eq!(viewer.session_transcript.as_deref(), Some("/p/s1.jsonl"));
        assert_eq!(
            viewer.agent_transcript.as_deref(),
            Some("/p/s1/subagents/agent-a1.jsonl")
        );
    }
}
