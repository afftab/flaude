//! Pure agent-status reducer (SPEC §7.4, §3.8, §3.9.2–3.9.3). The app owns an [`AgentState`] per
//! tab, feeds it hook events via [`reduce`], and calls [`tick`] from a timer (see
//! [`AgentState::next_deadline`]).
//!
//! Debounce: a `Stop` arriving while `Working` does not flip the phase immediately; it records a
//! pending transition (`Done`, or `Idle` when the tab is active) that resolves 1.5 s later via
//! [`tick`]. Any new activity event in the meantime cancels it (quiet gaps between tool calls).
//!
//! Background work (SPEC §3.12): a `Stop` whose `background` lists running sub-agents means
//! the turn is paused waiting for them, not over. The tab stays `Working` with no pending
//! transition, [`AgentState::background`] names the work for the subtitle, and only the
//! sub-agents it still lists stay as rows. Other task types (a dev server's `shell` task) are
//! long-lived and never hold the turn: a `Stop` listing only them ends it like an empty list.
//! The wait ends like a turn does: a `Stop` or `SubagentStop` with no running sub-agent, a
//! `SessionEnd`, or new activity (which clears the list).
//!
//! `SessionStart` starts a new session (Idle, no children) except when it continues the
//! current one: a compaction (`source: compact`) or a resume while a turn is running keeps
//! the phase and the sub-agents.
//!
//! The state also carries what the sidebar shows (SPEC §3.8): which agent the tab runs
//! ([`AgentKind`]), its session title, the last tool it used, and what a `NeedsInput` phase
//! waits for ([`Awaiting`]). `SessionEnd` clears all of it (SPEC §3.8.4).
//!
//! Sub-agents (SPEC §3.9.2): events carrying an `agent_id` belong to that child, not to the
//! parent; `SubagentStart` adds a child, `SubagentStop` finishes it, and a finished child is
//! removed [`SUBAGENT_LINGER`] later by the same one-shot deadline mechanism (no polling).

use crate::protocol::{AgentEvent, BackgroundTask, SessionInfoParams};
use std::time::{Duration, Instant};

pub const DEBOUNCE: Duration = Duration::from_millis(1500);
/// How long a finished sub-agent keeps its done dot before its row goes away (SPEC §3.9.3).
pub const SUBAGENT_LINGER: Duration = Duration::from_secs(3);
/// Most sub-agents kept per tab; beyond it the oldest is dropped (SPEC §3.9.2).
pub const MAX_SUBAGENTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentPhase {
    #[default]
    Idle,
    Working,
    NeedsInput,
    Done,
}

/// Which agent runs in a tab (SPEC §3.8.2). Every agent a tab can show has its own variant;
/// [`AgentKind::Other`] is the generic diamond for anything classification cannot name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentKind {
    #[default]
    Shell,
    Claude,
    Codex,
    Gemini,
    OpenCode,
    Aider,
    Amp,
    /// Prime Agent (`prime-agent`). Draws a tapered double prime.
    PrimeAgent,
    /// Any other agent: a future CLI, or an unknown name from an older sender. Draws `◆`.
    Other,
}

impl AgentKind {
    /// Lowercase name used by `flaude-ctl tab list`: `shell`, `claude`, `codex`, `gemini`,
    /// `opencode`, `aider`, `amp`, `prime-agent`, `other`.
    pub fn name(self) -> &'static str {
        match self {
            AgentKind::Shell => "shell",
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Gemini => "gemini",
            AgentKind::OpenCode => "opencode",
            AgentKind::Aider => "aider",
            AgentKind::Amp => "amp",
            AgentKind::PrimeAgent => "prime-agent",
            AgentKind::Other => "other",
        }
    }
}

/// The kind a protocol name stands for; `None` for a name this build does not know.
pub fn kind_from_name(name: &str) -> Option<AgentKind> {
    match name {
        "shell" => Some(AgentKind::Shell),
        "claude" => Some(AgentKind::Claude),
        "codex" => Some(AgentKind::Codex),
        "gemini" => Some(AgentKind::Gemini),
        "opencode" => Some(AgentKind::OpenCode),
        "aider" => Some(AgentKind::Aider),
        "amp" => Some(AgentKind::Amp),
        "prime-agent" => Some(AgentKind::PrimeAgent),
        "other" => Some(AgentKind::Other),
        _ => None,
    }
}

/// The agent name in a hook event mapped to an [`AgentKind`]. An empty name is a plain
/// shell; an unknown non-empty name keeps its own identity as [`AgentKind::Other`], so a
/// sender that names a new agent still gets a row (additive protocol).
pub fn parse_kind(agent: &str) -> AgentKind {
    if agent.is_empty() {
        return AgentKind::Shell;
    }
    kind_from_name(agent).unwrap_or(AgentKind::Other)
}

/// What a `NeedsInput` phase waits for; picks the subtitle (SPEC §3.8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Awaiting {
    /// A permission prompt for a tool.
    Permission,
    /// A notification (the agent wants attention).
    Notice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub to: AgentPhase,
    pub deadline: Instant,
}

/// One sub-agent running under a tab's agent (SPEC §3.9.2), identified by its hook `agent_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubAgent {
    /// Hook `agent_id`; events carrying it are routed to this child.
    pub id: String,
    /// Hook `agent_type` (e.g. `Explore`); `None` when the agent reported none.
    pub kind: Option<String>,
    pub phase: AgentPhase,
    /// Last tool the sub-agent used; drives the activity part of its label (SPEC §3.9.4).
    pub last_tool: Option<String>,
    /// What a `NeedsInput` phase is waiting for.
    pub awaiting: Option<Awaiting>,
    /// Set once the phase is `Done`: when the row is removed (one-shot, SPEC §3.9.3).
    pub expires: Option<Instant>,
    /// The sub-agent's own transcript file, when a `SubagentStop` named it (SPEC §3.18).
    pub transcript: Option<String>,
}

/// Everything known about the agent running in one tab.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentState {
    pub phase: AgentPhase,
    pub pending: Option<Pending>,
    pub kind: AgentKind,
    /// Agent session title; shown when the user did not rename the tab (SPEC §3.8.1).
    pub session_title: Option<String>,
    /// Last tool name the agent reported; drives the activity subtitle (SPEC §3.8.3).
    pub last_tool: Option<String>,
    /// What a `NeedsInput` phase is waiting for.
    pub awaiting: Option<Awaiting>,
    /// Sub-agents in start order (SPEC §3.9.2); at most [`MAX_SUBAGENTS`].
    pub subagents: Vec<SubAgent>,
    /// Background work the latest `Stop` / `SubagentStop` reported as still running
    /// (SPEC §3.12.2); empty while the agent works on its own or is idle.
    pub background: Vec<BackgroundTask>,
    /// Scheduled session crons the latest `Stop` / `SubagentStop` reported (SPEC §3.12.2):
    /// they never keep the tab `Working`.
    pub crons: u32,
    /// The session transcript file the latest event named (SPEC §3.18): a path, never content.
    pub transcript: Option<String>,
}

/// The subtitle for a tab waiting on background work (SPEC §3.12.2): the one kind of task
/// running (`Background: subagent`), or the count when several kinds are mixed
/// (`Background: 3 tasks`). `None` when nothing is in flight.
pub fn background_label(tasks: &[BackgroundTask]) -> Option<String> {
    let first = tasks.first()?;
    if tasks.iter().all(|task| task.kind == first.kind) {
        return Some(format!("Background: {}", first.kind));
    }
    Some(format!("Background: {} tasks", tasks.len()))
}

impl AgentState {
    pub fn new(phase: AgentPhase) -> Self {
        AgentState {
            phase,
            ..AgentState::default()
        }
    }
    /// `self` with a fresh phase, keeping the identity fields and the sub-agents.
    fn with_phase(mut self, phase: AgentPhase) -> AgentState {
        self.phase = phase;
        self.pending = None;
        self.awaiting = None;
        self
    }
    /// When the app should next call [`tick`]: the pending phase transition, the next
    /// expiring sub-agent, whichever comes first.
    pub fn next_deadline(&self) -> Option<Instant> {
        let expiring = self
            .subagents
            .iter()
            .filter_map(|child| child.expires)
            .min();
        match (self.pending.map(|p| p.deadline), expiring) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(only), None) | (None, Some(only)) => Some(only),
            (None, None) => None,
        }
    }
    /// The tab was activated (SPEC §7.2.2): `Done` (also a pending `Done`) becomes `Idle`.
    pub fn on_activate(mut self) -> Self {
        if self.phase == AgentPhase::Done {
            self.phase = AgentPhase::Idle;
        }
        if matches!(
            self.pending,
            Some(Pending {
                to: AgentPhase::Done,
                ..
            })
        ) {
            self.pending = Some(Pending {
                to: AgentPhase::Idle,
                deadline: self.pending.unwrap().deadline,
            });
        }
        self
    }
}

/// Normalized meaning of an agent event, independent of the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Activity,
    NeedsInput,
    /// Notification that only means "idle": ignored unless the agent is working.
    IdleNotice,
    TurnEnd,
    Interrupt,
    SessionStart,
    SessionEnd,
    /// A sub-agent was spawned (Claude and Codex `SubagentStart`).
    SubagentStart,
    /// A sub-agent finished (Claude and Codex `SubagentStop`).
    SubagentStop,
    Ignore,
}

fn classify(e: &AgentEvent) -> Kind {
    // Claude and Codex hooks share event names; Codex's legacy `notify` type is also mapped.
    match e.event.as_str() {
        // An aborted tool is not progress (SPEC §3.12.4): it ends the activity like an
        // interrupt does, and the next tool event sets `Working` again.
        "PostToolUseFailure" if e.is_interrupt == Some(true) => Kind::Interrupt,
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => Kind::Activity,
        "PermissionRequest" => Kind::NeedsInput,
        "Notification" => match e.notification_type.as_deref() {
            Some("idle_prompt") => Kind::IdleNotice,
            _ => Kind::NeedsInput,
        },
        "Stop" | "StopFailure" | "agent-turn-complete" => Kind::TurnEnd,
        "SessionStart" => Kind::SessionStart,
        "SessionEnd" => Kind::SessionEnd,
        "Interrupt" => Kind::Interrupt,
        "SubagentStart" => Kind::SubagentStart,
        "SubagentStop" => Kind::SubagentStop,
        // Anything unknown leaves the state alone.
        _ => Kind::Ignore,
    }
}

/// Merge the identity fields of `e` (which agent, which session) into `state`
/// (SPEC §3.8.4: any agent event marks the tab, `SessionEnd` clears everything).
fn with_identity(mut state: AgentState, e: &AgentEvent) -> AgentState {
    state.kind = parse_kind(&e.agent);
    if let Some(title) = &e.session_title {
        state.session_title = Some(title.clone());
    }
    state
}

/// Apply one event. `viewing` decides whether a finished turn becomes `Done` or `Idle`:
/// the user is looking at the tab (the tab is active AND the app is frontmost, SPEC §7.7.2).
/// Events carrying an `agent_id` update that sub-agent instead of the parent (SPEC §3.9.2).
pub fn reduce(state: AgentState, e: &AgentEvent, now: Instant, viewing: bool) -> AgentState {
    let mut next = reduce_event(state, e, now, viewing);
    remember_transcripts(&mut next, e);
    next
}

/// Keep the transcript paths an event names (SPEC §3.18): the session's, and a sub-agent's own
/// file from its `SubagentStop`. Paths only; nothing is ever read from them here.
fn remember_transcripts(state: &mut AgentState, e: &AgentEvent) {
    if let Some(path) = &e.transcript_path {
        state.transcript = Some(path.clone());
    }
    let (Some(id), Some(path)) = (e.agent_id.as_deref(), e.agent_transcript_path.as_ref()) else {
        return;
    };
    if let Some(child) = state.subagents.iter_mut().find(|child| child.id == id) {
        child.transcript = Some(path.clone());
    }
}

fn reduce_event(state: AgentState, e: &AgentEvent, now: Instant, viewing: bool) -> AgentState {
    let state = tick(state, now);
    let kind = classify(e);
    match kind {
        // Sub-agent lifecycle events never touch the parent's phase (SPEC §7.4.1).
        Kind::SubagentStart => start_subagent(state, e),
        Kind::SubagentStop => stop_subagent(state, e, now, viewing),
        Kind::Ignore => state,
        _ if e.agent_id.is_some() => reduce_subagent(state, e, kind, now),
        _ => reduce_root(state, e, kind, now, viewing),
    }
}

/// `Done` (and worth a notification) when the user is not looking at the tab, `Idle` when
/// they are.
fn end_target(viewing: bool) -> AgentPhase {
    if viewing {
        AgentPhase::Idle
    } else {
        AgentPhase::Done
    }
}

/// `session.info` from the status-line bridge (SPEC §3.11.4): the newest non-empty
/// `session_name` becomes the session title, whatever source set the previous one (a hook
/// `session_title` or an earlier status line), and a tab that did not know its agent is the
/// named agent from now on (Claude unless the request says otherwise). The phase is not
/// touched: the status line says nothing about activity. Identical values are dropped by
/// the store.
pub fn session_info(state: &mut AgentState, params: &SessionInfoParams) {
    if state.kind == AgentKind::Shell {
        let agent = params.agent.as_deref().unwrap_or("claude");
        state.kind = parse_kind(agent);
    }
    if let Some(name) = params
        .session_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        state.session_title = Some(name.to_owned());
    }
}

/// The parent agent's own event (no `agent_id`).
fn reduce_root(
    state: AgentState,
    e: &AgentEvent,
    kind: Kind,
    now: Instant,
    viewing: bool,
) -> AgentState {
    match kind {
        Kind::Activity => {
            let mut next = with_identity(state.with_phase(AgentPhase::Working), e);
            next.last_tool = e.tool_name.clone();
            // The agent works on its own again: whatever background work an earlier Stop
            // reported no longer describes the tab (SPEC §3.12.2).
            next.background = Vec::new();
            next
        }
        Kind::NeedsInput => {
            let mut next = with_identity(state.with_phase(AgentPhase::NeedsInput), e);
            next.awaiting = Some(waiting_for(e));
            if e.tool_name.is_some() {
                next.last_tool = e.tool_name.clone();
            }
            next
        }
        Kind::IdleNotice => with_identity(state, e),
        Kind::TurnEnd => turn_end(state, e, now, viewing),
        Kind::Interrupt => {
            let next = AgentState {
                background: Vec::new(),
                ..state.with_phase(AgentPhase::Idle)
            };
            with_identity(clear_subagents(next), e)
        }
        Kind::SessionStart => {
            if session_continues(&state, e) {
                return with_identity(state, e);
            }
            AgentState {
                kind: parse_kind(&e.agent),
                // The newest non-empty title wins (SPEC §3.8.1): a SessionStart without one
                // keeps the title the status line or an earlier event set.
                session_title: e.session_title.clone().or(state.session_title),
                ..AgentState::new(AgentPhase::Idle)
            }
        }
        Kind::SessionEnd => AgentState::default(),
        Kind::SubagentStart | Kind::SubagentStop | Kind::Ignore => state,
    }
}

/// Whether a `SessionStart` continues what the tab is doing (Claude's `source`): a compaction
/// keeps the turn and its sub-agents, and so does a resume while a turn is running. A
/// startup, a clear, a resume at rest, or an event without a `source` starts a new session.
fn session_continues(state: &AgentState, e: &AgentEvent) -> bool {
    match e.source.as_deref() {
        Some("compact") => true,
        Some("resume") => state.phase == AgentPhase::Working,
        _ => false,
    }
}

/// Whether a `Stop` / `SubagentStop` background list keeps the tab `Working` (SPEC §3.12.2):
/// only running sub-agents do. Other task types (a dev server's `shell` task, a monitor) are
/// long-lived and never end on their own, so they never hold the turn.
fn holds_working(background: &[BackgroundTask]) -> bool {
    background.iter().any(|task| task.kind == "subagent")
}

/// The parent's turn ended (SPEC §3.9.3, §3.12.2). With sub-agents still running in the
/// background the tab stays `Working` and keeps the children it still lists; otherwise it
/// becomes `Done`/`Idle` (through the debounce when it was working) and every child goes.
fn turn_end(state: AgentState, e: &AgentEvent, now: Instant, viewing: bool) -> AgentState {
    if holds_working(&e.background) {
        return waiting_on_background(state, e);
    }
    let next = match state.phase {
        AgentPhase::Working => AgentState {
            pending: Some(Pending {
                to: end_target(viewing),
                deadline: now + DEBOUNCE,
            }),
            ..state.with_phase(AgentPhase::Working)
        },
        _ => state.with_phase(end_target(viewing)),
    };
    let next = AgentState {
        background: Vec::new(),
        crons: e.crons.unwrap_or(0),
        ..next
    };
    with_identity(clear_subagents(next), e)
}

/// `Stop` with sub-agents still in flight (SPEC §3.12.2): the turn is paused, not over. No
/// pending transition, so nothing turns the tab `Done` until a later event says so.
fn waiting_on_background(state: AgentState, e: &AgentEvent) -> AgentState {
    let mut next = AgentState {
        background: e.background.clone(),
        crons: e.crons.unwrap_or(0),
        ..state.with_phase(AgentPhase::Working)
    };
    keep_listed_children(&mut next, &e.background);
    with_identity(next, e)
}

/// Keep only the sub-agents the Stop event still lists as running (SPEC §3.12.3): for every
/// `subagent` entry of `background` one running child of that agent type, the newest first.
/// Finished children go like the unlisted ones.
fn keep_listed_children(state: &mut AgentState, background: &[BackgroundTask]) {
    let mut kept: Vec<SubAgent> = Vec::new();
    for child in state.subagents.iter().rev() {
        if child.phase != AgentPhase::Done && is_listed(child, background, &kept) {
            kept.push(child.clone());
        }
    }
    kept.reverse();
    state.subagents = kept;
}

/// Whether one more running child of this agent type is still listed in `background`.
fn is_listed(child: &SubAgent, background: &[BackgroundTask], kept: &[SubAgent]) -> bool {
    let listed = background
        .iter()
        .filter(|task| task.kind == "subagent" && task.agent_type == child.kind)
        .count();
    let already_kept = kept.iter().filter(|other| other.kind == child.kind).count();
    already_kept < listed
}

/// What a `NeedsInput` event waits for: a permission prompt when it names a tool.
fn waiting_for(e: &AgentEvent) -> Awaiting {
    if e.tool_name.is_some() {
        Awaiting::Permission
    } else {
        Awaiting::Notice
    }
}

/// `SubagentStart`: add the child, or restart a known one (Claude resumes sub-agents with the
/// same `agent_id`). An event without an `agent_id` cannot be shown and is ignored.
fn start_subagent(mut state: AgentState, e: &AgentEvent) -> AgentState {
    let Some(id) = e.agent_id.as_deref() else {
        return state;
    };
    if let Some(index) = state.subagents.iter().position(|child| child.id == id) {
        state.subagents[index] = running_subagent(id, e);
        return state;
    }
    if state.subagents.len() >= MAX_SUBAGENTS {
        state.subagents.remove(0);
    }
    state.subagents.push(running_subagent(id, e));
    state
}

/// `SubagentStop`: the child shows its done dot and is removed [`SUBAGENT_LINGER`] later.
/// An unknown id creates a finished child, which then goes away on its own. The event also
/// reports the parent's background work, which [`merge_background`] applies.
fn stop_subagent(mut state: AgentState, e: &AgentEvent, now: Instant, viewing: bool) -> AgentState {
    if let Some(id) = e.agent_id.as_deref()
        && let Some(child) = subagent_entry(&mut state, id, e)
    {
        finish(child, now);
    }
    merge_background(state, e, now, viewing)
}

/// A `SubagentStop` carries the parent session's `background_tasks` like a `Stop` does
/// (SPEC §3.12.2). While the tab is `Working` only because of that work, a list that still
/// runs sub-agents updates what the subtitle names and any other list ends the wait exactly
/// like a `Stop`; a tab working on its own, or already idle, keeps its phase (SPEC §7.4.1).
fn merge_background(
    mut state: AgentState,
    e: &AgentEvent,
    now: Instant,
    viewing: bool,
) -> AgentState {
    let waiting = state.phase == AgentPhase::Working && holds_working(&state.background);
    state.crons = e.crons.unwrap_or(0);
    if !waiting {
        // Working on its own (or at rest): only a `Stop` starts a wait, so the list this
        // event carries is not recorded and a later empty list has no wait to end.
        return state;
    }
    state.background = if holds_working(&e.background) {
        e.background.clone()
    } else {
        Vec::new()
    };
    if state.background.is_empty() {
        state.pending = Some(Pending {
            to: end_target(viewing),
            deadline: now + DEBOUNCE,
        });
    }
    state
}

/// An event that fired inside a sub-agent updates that child, not the parent.
fn reduce_subagent(mut state: AgentState, e: &AgentEvent, kind: Kind, now: Instant) -> AgentState {
    let Some(id) = e.agent_id.as_deref() else {
        return state;
    };
    let Some(child) = subagent_entry(&mut state, id, e) else {
        return state;
    };
    match kind {
        Kind::Activity => {
            child.phase = AgentPhase::Working;
            child.last_tool = e.tool_name.clone();
            child.awaiting = None;
            child.expires = None;
        }
        Kind::NeedsInput => {
            child.phase = AgentPhase::NeedsInput;
            child.awaiting = Some(waiting_for(e));
            if e.tool_name.is_some() {
                child.last_tool = e.tool_name.clone();
            }
            child.expires = None;
        }
        Kind::IdleNotice => {}
        Kind::TurnEnd | Kind::Interrupt | Kind::SessionEnd => finish(child, now),
        Kind::SessionStart => *child = running_subagent(id, e),
        Kind::SubagentStart | Kind::SubagentStop | Kind::Ignore => {}
    }
    state
}

/// A running child as described by `e`.
fn running_subagent(id: &str, e: &AgentEvent) -> SubAgent {
    SubAgent {
        id: id.to_owned(),
        kind: e.agent_type.clone(),
        phase: AgentPhase::Working,
        last_tool: e.tool_name.clone(),
        awaiting: None,
        expires: None,
        transcript: e.agent_transcript_path.clone(),
    }
}

/// The child with `id`, created lazily (running, no activity yet) when it is unknown
/// (SPEC §3.9.2: a non-start event for an unknown id creates the child).
fn subagent_entry<'a>(
    state: &'a mut AgentState,
    id: &str,
    e: &AgentEvent,
) -> Option<&'a mut SubAgent> {
    if let Some(index) = state.subagents.iter().position(|child| child.id == id) {
        return Some(&mut state.subagents[index]);
    }
    if state.subagents.len() >= MAX_SUBAGENTS {
        state.subagents.remove(0);
    }
    state.subagents.push(running_subagent(id, e));
    state.subagents.last_mut()
}

/// A child has finished: done dot now, removal later.
fn finish(child: &mut SubAgent, now: Instant) {
    child.phase = AgentPhase::Done;
    child.awaiting = None;
    child.expires = Some(now + SUBAGENT_LINGER);
}

/// Drop every sub-agent (the parent's turn or session ended, SPEC §3.9.3).
fn clear_subagents(mut state: AgentState) -> AgentState {
    state.subagents.clear();
    state
}

/// Resolve a pending transition whose deadline has passed and remove finished sub-agents
/// whose linger time is up (SPEC §3.9.3).
pub fn tick(mut state: AgentState, now: Instant) -> AgentState {
    if let Some(pending) = state.pending
        && now >= pending.deadline
    {
        state.phase = pending.to;
        state.pending = None;
    }
    state
        .subagents
        .retain(|child| child.expires.is_none_or(|deadline| now < deadline));
    state
}

#[cfg(test)]
mod tests;
