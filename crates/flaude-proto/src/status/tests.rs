//! Unit tests for the background-task status classification.

use super::*;

fn task(kind: &str, agent_type: Option<&str>) -> BackgroundTask {
    BackgroundTask {
        kind: kind.to_owned(),
        agent_type: agent_type.map(str::to_owned),
    }
}

fn ev(name: &str) -> AgentEvent {
    AgentEvent {
        tab_id: "t".into(),
        agent: "claude".into(),
        event: name.into(),
        session_id: None,
        session_title: None,
        tool_name: None,
        notification_type: None,
        agent_id: None,
        agent_type: None,
        background: Vec::new(),
        crons: None,
        is_interrupt: None,
        source: None,
        transcript_path: None,
        agent_transcript_path: None,
        payload: Default::default(),
    }
}
fn e(name: &str) -> AgentEvent {
    ev(name)
}
/// A tool event (PreToolUse/PostToolUse shape).
fn tool(name: &str, tool_name: &str) -> AgentEvent {
    let mut event = ev(name);
    event.tool_name = Some(tool_name.into());
    event
}
/// A Notification with a notification_type.
fn notice(notification_type: Option<&str>) -> AgentEvent {
    let mut event = ev("Notification");
    event.notification_type = notification_type.map(str::to_owned);
    event
}

#[test]
fn working_events() {
    let t0 = Instant::now();
    for n in ["UserPromptSubmit", "PreToolUse", "PostToolUse"] {
        let s = reduce(AgentState::default(), &e(n), t0, true);
        assert_eq!(s.phase, AgentPhase::Working, "{n}");
    }
}

#[test]
fn needs_input_then_resume() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::new(AgentPhase::Working),
        &e("PermissionRequest"),
        t0,
        false,
    );
    assert_eq!(s.phase, AgentPhase::NeedsInput);
    let s = reduce(s, &e("PostToolUse"), t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    let s = reduce(s, &notice(Some("permission_prompt")), t0, false);
    assert_eq!(s.phase, AgentPhase::NeedsInput);
    // Stop while waiting for input resolves immediately
    let s = reduce(s, &e("Stop"), t0, false);
    assert_eq!(s.phase, AgentPhase::Done);
}

#[test]
fn idle_prompt_notification_does_not_flag_needs_input() {
    let t0 = Instant::now();
    let n = notice(Some("idle_prompt"));
    let s = reduce(AgentState::new(AgentPhase::Done), &n, t0, false);
    assert_eq!(s.phase, AgentPhase::Done);
    let s = reduce(AgentState::default(), &n, t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    // no notification_type -> needs input
    assert_eq!(
        reduce(AgentState::default(), &notice(None), t0, false).phase,
        AgentPhase::NeedsInput
    );
}

#[test]
fn needs_input_remembers_what_it_waits_for() {
    let t0 = Instant::now();
    let permission = reduce(
        AgentState::new(AgentPhase::Working),
        &tool("PermissionRequest", "Bash"),
        t0,
        false,
    );
    assert_eq!(permission.awaiting, Some(Awaiting::Permission));
    assert_eq!(permission.last_tool.as_deref(), Some("Bash"));
    let notified = reduce(
        AgentState::new(AgentPhase::Working),
        &notice(None),
        t0,
        false,
    );
    assert_eq!(notified.awaiting, Some(Awaiting::Notice));
    // continuing clears the waiting state
    let s = reduce(permission, &e("PostToolUse"), t0, false);
    assert_eq!(s.awaiting, None);
}

#[test]
fn stop_debounce_inactive() {
    let t0 = Instant::now();
    let s = reduce(AgentState::default(), &e("PreToolUse"), t0, false);
    let s = reduce(s, &e("Stop"), t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.next_deadline(), Some(t0 + DEBOUNCE));
    assert_eq!(
        tick(s.clone(), t0 + Duration::from_millis(1499)).phase,
        AgentPhase::Working
    );
    let resolved = tick(s, t0 + DEBOUNCE);
    assert_eq!(resolved.phase, AgentPhase::Done);
    assert_eq!(resolved.pending, None);
}

#[test]
fn stop_debounce_on_the_viewed_tab_goes_idle() {
    let t0 = Instant::now();
    // `viewing` = the tab is active AND the app is frontmost (SPEC §7.7.2)
    let s = reduce(AgentState::new(AgentPhase::Working), &e("Stop"), t0, true);
    assert_eq!(tick(s, t0 + DEBOUNCE).phase, AgentPhase::Idle);
}

/// A turn on the active tab still finishes `Done` while the app is in the background
/// (the user is not looking at it, SPEC §7.7.2), and the view acknowledges the `Done`
/// when the app comes back (§7.2.2).
#[test]
fn an_active_tab_in_a_background_app_finishes_done_and_clears_on_return() {
    let t0 = Instant::now();
    // the tab is active, but the app is not frontmost: `viewing` is false
    let s = reduce(AgentState::new(AgentPhase::Working), &e("Stop"), t0, false);
    let done = tick(s, t0 + DEBOUNCE);
    assert_eq!(done.phase, AgentPhase::Done);
    // the app becomes active again: the view acknowledges the Done
    assert_eq!(done.on_activate().phase, AgentPhase::Idle);
}

#[test]
fn activity_cancels_pending() {
    let t0 = Instant::now();
    let s = reduce(AgentState::new(AgentPhase::Working), &e("Stop"), t0, false);
    let s = reduce(s, &e("PreToolUse"), t0 + Duration::from_millis(500), false);
    assert_eq!(s.pending, None);
    assert_eq!(
        tick(s, t0 + Duration::from_secs(10)).phase,
        AgentPhase::Working
    );
}

#[test]
fn expired_pending_resolves_before_next_event() {
    let t0 = Instant::now();
    let s = reduce(AgentState::new(AgentPhase::Working), &e("Stop"), t0, false);
    // subagent stop later: pending resolved to Done and stays
    let s = reduce(s, &e("SubagentStop"), t0 + Duration::from_secs(5), false);
    assert_eq!(s.phase, AgentPhase::Done);
}

#[test]
fn subagent_stop_no_change() {
    let t0 = Instant::now();
    let s = AgentState::new(AgentPhase::Working);
    let after = reduce(s.clone(), &e("SubagentStop"), t0, false);
    assert_eq!(after, s);
}

#[test]
fn session_end_resets_everything() {
    let t0 = Instant::now();
    let mut start = e("SessionStart");
    start.session_title = Some("Refactor auth middleware".into());
    let s = reduce(AgentState::default(), &start, t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert_eq!(s.kind, AgentKind::Claude);
    assert_eq!(s.session_title.as_deref(), Some("Refactor auth middleware"));
    let working = reduce(s, &tool("PreToolUse", "Edit"), t0, false);
    assert_eq!(working.phase, AgentPhase::Working);
    assert_eq!(working.last_tool.as_deref(), Some("Edit"));
    let stopped = reduce(working, &e("Stop"), t0, false);
    assert_eq!(tick(stopped.clone(), t0 + DEBOUNCE).phase, AgentPhase::Done);
    assert_eq!(
        reduce(stopped, &e("SessionEnd"), t0, false),
        AgentState::default()
    );
}

#[test]
fn session_start_resets_phase_but_keeps_the_new_session() {
    let t0 = Instant::now();
    let mut start = ev("SessionStart");
    start.agent = "codex".into();
    let s = reduce(AgentState::new(AgentPhase::Working), &start, t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert_eq!(s.kind, AgentKind::Codex);
    assert_eq!(s.session_title, None);
    assert_eq!(s.last_tool, None);
}

#[test]
fn session_start_keeps_the_newest_non_empty_title() {
    let t0 = Instant::now();
    // the status line titled the session; a SessionStart without a custom title must
    // not erase that (SPEC §3.8.1: newest non-empty value from either source wins)
    let titled = AgentState {
        session_title: Some("Auth refactor".into()),
        background: vec![task("shell", None)],
        ..AgentState::default()
    };
    let s = reduce(titled, &e("SessionStart"), t0, false);
    assert_eq!(s.session_title.as_deref(), Some("Auth refactor"));
    assert!(
        s.background.is_empty(),
        "a new session has nothing in flight"
    );
    // a SessionStart that carries a custom title is newer and wins
    let mut named = e("SessionStart");
    named.session_title = Some("Renamed".into());
    assert_eq!(
        reduce(s, &named, t0, false).session_title.as_deref(),
        Some("Renamed")
    );
    // SessionEnd still clears everything
    let ended = AgentState {
        session_title: Some("Auth refactor".into()),
        ..AgentState::default()
    };
    assert_eq!(
        reduce(ended, &e("SessionEnd"), t0, false),
        AgentState::default()
    );
}

fn info(session_name: Option<&str>) -> SessionInfoParams {
    SessionInfoParams {
        tab_id: "t".into(),
        agent: Some("claude".into()),
        session_id: Some("s1".into()),
        session_name: session_name.map(str::to_owned),
        model: Some("Opus".into()),
    }
}

#[test]
fn session_info_titles_the_tab_and_names_the_agent() {
    let mut s = AgentState::new(AgentPhase::Idle);
    session_info(&mut s, &info(Some("Auth refactor")));
    assert_eq!(s.session_title.as_deref(), Some("Auth refactor"));
    assert_eq!(s.kind, AgentKind::Claude);
    // the phase never moves on a status-line report
    assert_eq!(s.phase, AgentPhase::Idle);
    assert_eq!(s.pending, None);
    // a known agent stays what it is
    let mut s = AgentState {
        kind: AgentKind::Codex,
        ..AgentState::new(AgentPhase::Working)
    };
    session_info(&mut s, &info(Some("Other title")));
    assert_eq!(s.kind, AgentKind::Codex);
    assert_eq!(s.phase, AgentPhase::Working);
    // no agent named: the bridge is Claude's, so the tab is a Claude tab
    let mut unnamed = info(None);
    unnamed.agent = None;
    let mut s = AgentState::default();
    session_info(&mut s, &unnamed);
    assert_eq!(s.kind, AgentKind::Claude);
}

#[test]
fn session_info_without_a_name_keeps_the_previous_title() {
    let mut s = AgentState {
        session_title: Some("Earlier".into()),
        ..AgentState::default()
    };
    session_info(&mut s, &info(None));
    assert_eq!(s.session_title.as_deref(), Some("Earlier"));
    // an empty name is no title either (newest non-empty wins, SPEC §3.8.1)
    session_info(&mut s, &info(Some("")));
    assert_eq!(s.session_title.as_deref(), Some("Earlier"));
}

#[test]
fn the_newest_non_empty_title_wins_across_hooks_and_the_status_line() {
    let t0 = Instant::now();
    // hook title first, then the status line: the status line is newer
    let mut started = e("SessionStart");
    started.session_title = Some("Hook title".into());
    let mut s = reduce(AgentState::default(), &started, t0, false);
    session_info(&mut s, &info(Some("Status title")));
    assert_eq!(s.session_title.as_deref(), Some("Status title"));
    // then a hook title again: newer still
    let mut renamed = e("SessionStart");
    renamed.session_title = Some("Renamed in Claude".into());
    let mut s = reduce(s, &renamed, t0, false);
    assert_eq!(s.session_title.as_deref(), Some("Renamed in Claude"));
    // a status line without a name (docs: absent until a title exists) keeps it
    session_info(&mut s, &info(None));
    assert_eq!(s.session_title.as_deref(), Some("Renamed in Claude"));
    // SessionEnd clears it, as for any session data
    let mut ended = s.clone();
    session_info(&mut ended, &info(Some("Late title")));
    assert_eq!(
        reduce(ended, &e("SessionEnd"), t0, false),
        AgentState::default()
    );
}

#[test]
fn activity_without_a_tool_clears_the_last_tool() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &tool("PreToolUse", "Edit"),
        t0,
        false,
    );
    assert_eq!(s.last_tool.as_deref(), Some("Edit"));
    let s = reduce(s, &e("UserPromptSubmit"), t0, false);
    assert_eq!(s.last_tool, None);
    assert_eq!(s.kind, AgentKind::Claude);
    assert_eq!(s.phase, AgentPhase::Working);
}

#[test]
fn unknown_agents_keep_their_own_identity() {
    let t0 = Instant::now();
    let mut gemini = ev("UserPromptSubmit");
    gemini.agent = "gemini".into();
    let s = reduce(AgentState::default(), &gemini, t0, false);
    assert_eq!(s.kind, AgentKind::Gemini);
    assert_eq!(s.phase, AgentPhase::Working);
    // a name this build does not know is still an agent, not a plain shell
    let mut unknown = ev("UserPromptSubmit");
    unknown.agent = "warp".into();
    let s = reduce(AgentState::default(), &unknown, t0, false);
    assert_eq!(s.kind, AgentKind::Other);
    assert_eq!(s.phase, AgentPhase::Working);
    // an empty name is the shell
    let mut shell = ev("UserPromptSubmit");
    shell.agent = String::new();
    let s = reduce(AgentState::default(), &shell, t0, false);
    assert_eq!(s.kind, AgentKind::Shell);
}

#[test]
fn kind_names_round_trip() {
    for kind in [
        AgentKind::Shell,
        AgentKind::Claude,
        AgentKind::Codex,
        AgentKind::Gemini,
        AgentKind::OpenCode,
        AgentKind::Aider,
        AgentKind::Amp,
        AgentKind::PrimeAgent,
        AgentKind::Other,
    ] {
        assert_eq!(kind_from_name(kind.name()), Some(kind));
    }
    assert_eq!(kind_from_name("nope"), None);
    assert_eq!(parse_kind(""), AgentKind::Shell);
    assert_eq!(parse_kind("other"), AgentKind::Other);
    // an older sender naming an agent this build lacks still gets the generic mark
    assert_eq!(parse_kind("cursor"), AgentKind::Other);
}

#[test]
fn any_event_sets_the_agent_kind() {
    let t0 = Instant::now();
    let s = reduce(AgentState::default(), &e("PermissionRequest"), t0, false);
    assert_eq!(s.kind, AgentKind::Claude);
    // a Stop as the very first event also marks the tab
    let s = reduce(AgentState::default(), &e("Stop"), t0, false);
    assert_eq!(s.kind, AgentKind::Claude);
    assert_eq!(s.phase, AgentPhase::Done);
}

#[test]
fn interrupt_resets_the_phase_but_keeps_the_session() {
    let t0 = Instant::now();
    let mut start = e("SessionStart");
    start.session_title = Some("Title".into());
    let s = reduce(AgentState::default(), &start, t0, false);
    let s = reduce(s, &tool("PreToolUse", "Edit"), t0, false);
    let s = reduce(s, &e("Interrupt"), t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert_eq!(s.kind, AgentKind::Claude);
    assert_eq!(s.session_title.as_deref(), Some("Title"));
    assert_eq!(s.awaiting, None);
}

#[test]
fn stop_when_not_working() {
    let t0 = Instant::now();
    assert_eq!(
        reduce(AgentState::default(), &e("Stop"), t0, false).phase,
        AgentPhase::Done
    );
    assert_eq!(
        reduce(AgentState::default(), &e("Stop"), t0, true).phase,
        AgentPhase::Idle
    );
}

#[test]
fn activation_clears_done() {
    let t0 = Instant::now();
    assert_eq!(
        AgentState::new(AgentPhase::Done).on_activate().phase,
        AgentPhase::Idle
    );
    let s = reduce(AgentState::new(AgentPhase::Working), &e("Stop"), t0, false).on_activate();
    assert_eq!(tick(s, t0 + DEBOUNCE).phase, AgentPhase::Idle);
}

#[test]
fn failure_events_map_like_their_successful_twins() {
    let t0 = Instant::now();
    let working = reduce(AgentState::default(), &e("PostToolUseFailure"), t0, false);
    assert_eq!(working.phase, AgentPhase::Working);
    let stopping = reduce(working, &e("StopFailure"), t0, false);
    assert_eq!(tick(stopping, t0 + DEBOUNCE).phase, AgentPhase::Done);
    assert_eq!(
        reduce(AgentState::default(), &e("StopFailure"), t0, true).phase,
        AgentPhase::Idle
    );
}

#[test]
fn codex_events() {
    let t0 = Instant::now();
    let mut x = e("UserPromptSubmit");
    x.agent = "codex".into();
    let s = reduce(AgentState::default(), &x, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    let s = reduce(s, &e("Interrupt"), t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert_eq!(
        reduce(AgentState::default(), &e("agent-turn-complete"), t0, false).phase,
        AgentPhase::Done
    );
}

// --- sub-agents (SPEC §3.9.2, §3.9.3) ----------------------------------------------

/// A sub-agent event: `name` with `id` / `kind` and optionally a tool.
fn sub(name: &str, id: &str, kind: Option<&str>, tool: Option<&str>) -> AgentEvent {
    let mut event = e(name);
    event.agent_id = Some(id.to_owned());
    event.agent_type = kind.map(str::to_owned);
    event.tool_name = tool.map(str::to_owned);
    event
}
fn child_ids(s: &AgentState) -> Vec<&str> {
    s.subagents.iter().map(|c| c.id.as_str()).collect()
}

#[test]
fn subagent_start_adds_a_child_and_leaves_the_parent_alone() {
    let t0 = Instant::now();
    let parent = reduce(
        AgentState::default(),
        &tool("PreToolUse", "Task"),
        t0,
        false,
    );
    let s = reduce(
        parent.clone(),
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    assert_eq!(child_ids(&s), ["a1"]);
    let child = &s.subagents[0];
    assert_eq!(child.kind.as_deref(), Some("Explore"));
    assert_eq!(child.phase, AgentPhase::Working);
    assert_eq!(child.last_tool, None);
    assert_eq!(child.expires, None);
    // SPEC §7.4.1: the root state is untouched (phase, tool, deadline).
    assert_eq!(s.phase, parent.phase);
    assert_eq!(s.last_tool.as_deref(), Some("Task"));
    assert_eq!(s.next_deadline(), parent.next_deadline());
    assert_eq!(s.kind, parent.kind);
}

#[test]
fn subagent_start_without_an_agent_id_is_ignored() {
    let t0 = Instant::now();
    let s = reduce(AgentState::default(), &e("SubagentStart"), t0, false);
    assert!(s.subagents.is_empty());
}

#[test]
fn events_with_an_agent_id_update_the_child_not_the_parent() {
    let t0 = Instant::now();
    let parent = reduce(
        AgentState::default(),
        &tool("PreToolUse", "Task"),
        t0,
        false,
    );
    let s = reduce(
        parent.clone(),
        &sub("PreToolUse", "a1", Some("Explore"), Some("Grep")),
        t0,
        false,
    );
    let child = &s.subagents[0];
    assert_eq!(child.phase, AgentPhase::Working);
    assert_eq!(child.last_tool.as_deref(), Some("Grep"));
    assert_eq!(s.last_tool.as_deref(), Some("Task"));
    assert_eq!(s.phase, parent.phase);
    // a permission prompt inside the sub-agent waits on the child only
    let s = reduce(
        s,
        &sub("PermissionRequest", "a1", None, Some("Bash")),
        t0,
        false,
    );
    assert_eq!(s.subagents[0].phase, AgentPhase::NeedsInput);
    assert_eq!(s.subagents[0].awaiting, Some(Awaiting::Permission));
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.awaiting, None);
    // a Stop carrying the agent_id finishes the child, not the parent
    let s = reduce(s, &sub("Stop", "a1", None, None), t0, false);
    assert_eq!(s.subagents[0].phase, AgentPhase::Done);
    assert_eq!(s.pending, None);
    assert_eq!(s.phase, AgentPhase::Working);
}

#[test]
fn unknown_agent_id_creates_the_child_lazily() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &sub("PreToolUse", "a9", Some("Plan"), Some("Read")),
        t0,
        false,
    );
    assert_eq!(child_ids(&s), ["a9"]);
    assert_eq!(s.subagents[0].kind.as_deref(), Some("Plan"));
    assert_eq!(s.subagents[0].phase, AgentPhase::Working);
    assert_eq!(s.phase, AgentPhase::Idle);
}

#[test]
fn subagent_stop_shows_done_then_the_deadline_removes_it() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    let s = reduce(
        s,
        &sub("SubagentStop", "a1", Some("Explore"), None),
        t0,
        false,
    );
    assert_eq!(s.subagents[0].phase, AgentPhase::Done);
    assert_eq!(s.next_deadline(), Some(t0 + SUBAGENT_LINGER));
    let before = tick(s.clone(), t0 + SUBAGENT_LINGER - Duration::from_millis(1));
    assert_eq!(child_ids(&before), ["a1"]);
    let after = tick(s, t0 + SUBAGENT_LINGER);
    assert!(after.subagents.is_empty());
    assert_eq!(after.next_deadline(), None);
    // SubagentStop for an id never started: a finished child that leaves on its own
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStop", "zz", None, None),
        t0,
        false,
    );
    assert_eq!(s.subagents[0].phase, AgentPhase::Done);
    assert!(tick(s, t0 + SUBAGENT_LINGER).subagents.is_empty());
}

#[test]
fn newer_events_cancel_or_reschedule_the_removal() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    let stopped = reduce(s, &sub("SubagentStop", "a1", None, None), t0, false);
    // a late tool event brings the child back: no deadline at all
    let resumed = reduce(
        stopped.clone(),
        &sub("PostToolUse", "a1", None, Some("Read")),
        t0 + Duration::from_secs(1),
        false,
    );
    assert_eq!(resumed.subagents[0].phase, AgentPhase::Working);
    assert_eq!(resumed.next_deadline(), None);
    // a second stop one second later moves the deadline one second later
    let again = reduce(
        stopped,
        &sub("SubagentStop", "a1", None, None),
        t0 + Duration::from_secs(1),
        false,
    );
    assert_eq!(
        again.next_deadline(),
        Some(t0 + SUBAGENT_LINGER + Duration::from_secs(1))
    );
}

#[test]
fn parent_turn_end_and_session_end_clear_children_at_once() {
    let t0 = Instant::now();
    let two = |t0: Instant| {
        let s = reduce(
            AgentState::default(),
            &sub("SubagentStart", "a1", Some("Explore"), None),
            t0,
            false,
        );
        reduce(
            s,
            &sub("SubagentStart", "a2", Some("Plan"), None),
            t0,
            false,
        )
    };
    assert_eq!(child_ids(&two(t0)), ["a1", "a2"]);
    let stopped = reduce(two(t0), &e("Stop"), t0, false);
    assert!(stopped.subagents.is_empty());
    // the parent's own debounce is unaffected
    assert_eq!(tick(stopped, t0 + DEBOUNCE).phase, AgentPhase::Done);
    let interrupted = reduce(two(t0), &e("Interrupt"), t0, false);
    assert!(interrupted.subagents.is_empty());
    let ended = reduce(two(t0), &e("SessionEnd"), t0, false);
    assert_eq!(ended, AgentState::default());
    let restarted = reduce(two(t0), &e("SessionStart"), t0, false);
    assert!(restarted.subagents.is_empty());
}

#[test]
fn the_parent_pending_debounce_still_runs_alongside_children() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    // The parent keeps working while the child runs; its Stop clears the child but
    // the pending Done is the only deadline left.
    let working = reduce(s, &tool("PreToolUse", "Task"), t0, false);
    let stopped = reduce(working, &e("Stop"), t0, false);
    assert!(stopped.subagents.is_empty());
    assert_eq!(stopped.next_deadline(), Some(t0 + DEBOUNCE));
}

#[test]
fn next_deadline_is_the_earliest_of_pending_and_children() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    let s = reduce(s, &sub("SubagentStop", "a1", None, None), t0, false);
    // child expires at t0 + 3 s; a parent Stop at t0 + 1 s is due earlier
    let later = t0 + Duration::from_secs(1);
    let s = reduce(s, &e("PreToolUse"), later, false);
    let s = reduce(s, &e("Stop"), later, false);
    // Stop clears the children, so only the debounce is left
    assert_eq!(s.next_deadline(), Some(later + DEBOUNCE));
    // without a parent Stop the child's deadline is the only one
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStop", "a1", None, None),
        later,
        false,
    );
    assert_eq!(s.next_deadline(), Some(later + SUBAGENT_LINGER));
}

#[test]
fn two_children_expire_on_their_own_deadlines() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStop", "a1", None, None),
        t0,
        false,
    );
    let t1 = t0 + Duration::from_secs(1);
    let s = reduce(s, &sub("SubagentStop", "a2", None, None), t1, false);
    assert_eq!(s.next_deadline(), Some(t0 + SUBAGENT_LINGER));
    let s = tick(s, t0 + SUBAGENT_LINGER);
    assert_eq!(child_ids(&s), ["a2"]);
    assert_eq!(s.next_deadline(), Some(t1 + SUBAGENT_LINGER));
    let s = tick(s, t1 + SUBAGENT_LINGER);
    assert!(s.subagents.is_empty());
}

#[test]
fn at_most_eight_children_are_kept() {
    let t0 = Instant::now();
    let mut s = AgentState::default();
    for n in 0..(MAX_SUBAGENTS + 2) {
        s = reduce(
            s,
            &sub("SubagentStart", &format!("a{n}"), Some("Explore"), None),
            t0,
            false,
        );
    }
    assert_eq!(s.subagents.len(), MAX_SUBAGENTS);
    // the oldest were dropped, the newest are kept
    assert_eq!(child_ids(&s)[0], "a2");
    assert_eq!(child_ids(&s).last().copied(), Some("a9"));
    // a known id is restarted in place, never duplicated
    let s = reduce(
        s,
        &sub("SubagentStart", "a5", Some("Plan"), None),
        t0,
        false,
    );
    assert_eq!(child_ids(&s).len(), MAX_SUBAGENTS);
    assert_eq!(s.subagents[3].id, "a5");
    assert_eq!(s.subagents[3].kind.as_deref(), Some("Plan"));
}

// --- background work (SPEC §3.12) -----------------------------------------------------

/// A `Stop` / `SubagentStop` carrying a background list.
fn with_background(mut event: AgentEvent, background: Vec<BackgroundTask>) -> AgentEvent {
    event.background = background;
    event
}

/// A parent that delegated to two sub-agents and whose turn ended while `Explore` still runs.
fn waiting(t0: Instant) -> AgentState {
    let s = reduce(
        AgentState::default(),
        &tool("PreToolUse", "Task"),
        t0,
        false,
    );
    let s = reduce(
        s,
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    let s = reduce(
        s,
        &sub("SubagentStart", "a2", Some("Plan"), None),
        t0,
        false,
    );
    let stop = with_background(e("Stop"), vec![task("subagent", Some("Explore"))]);
    reduce(s, &stop, t0, false)
}

/// A parent that delegated to two sub-agents and finished a third just before its Stop.
fn delegating(t0: Instant) -> AgentState {
    let s = reduce(
        AgentState::default(),
        &tool("PreToolUse", "Task"),
        t0,
        false,
    );
    let s = reduce(
        s,
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    let s = reduce(
        s,
        &sub("SubagentStart", "a2", Some("Plan"), None),
        t0,
        false,
    );
    // a child that finished just before the parent's Stop lingers with its done dot
    reduce(
        s,
        &sub("SubagentStop", "a3", Some("Explore"), None),
        t0,
        false,
    )
}

#[test]
fn stop_with_background_work_keeps_working() {
    let t0 = Instant::now();
    let stop = with_background(
        e("Stop"),
        vec![task("subagent", Some("Explore")), task("shell", None)],
    );
    let s = reduce(delegating(t0), &stop, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(
        s.pending, None,
        "no debounce to Done while work is in flight"
    );
    assert_eq!(s.next_deadline(), None);
    assert_eq!(s.background, stop.background);
    // the parent's own tool is still what it last did; the kind is still known
    assert_eq!(s.last_tool.as_deref(), Some("Task"));
    assert_eq!(s.kind, AgentKind::Claude);
}

#[test]
fn stop_with_background_work_keeps_the_listed_children() {
    let t0 = Instant::now();
    let before = delegating(t0);
    assert_eq!(child_ids(&before), ["a1", "a2", "a3"]);
    let stop = with_background(
        e("Stop"),
        vec![task("subagent", Some("Explore")), task("shell", None)],
    );
    let s = reduce(before, &stop, t0, false);
    // only the listed running Explore child stays; Plan and the finished one go
    assert_eq!(child_ids(&s), ["a1"]);
    assert_eq!(s.subagents[0].phase, AgentPhase::Working);
}

/// A tab working on its own (no `Stop` yet) must not start waiting just because a
/// `SubagentStop` listed running sub-agents: the later empty list would then end a turn
/// nobody ended.
/// The viewer finds a sub-agent's file from two paths the hooks name (SPEC §3.18): the
/// session's, from any event, and the agent's own, from its `SubagentStop`.
#[test]
fn transcript_paths_are_remembered_from_the_events_that_name_them() {
    let t0 = Instant::now();
    let mut start = sub("SubagentStart", "a1", Some("Explore"), None);
    start.transcript_path = Some("/p/s1.jsonl".to_string());
    let s = reduce(AgentState::default(), &start, t0, false);
    assert_eq!(s.transcript.as_deref(), Some("/p/s1.jsonl"));
    assert_eq!(
        s.subagents[0].transcript, None,
        "SubagentStart names no agent file"
    );
    let mut stop = sub("SubagentStop", "a1", Some("Explore"), None);
    stop.agent_transcript_path = Some("/p/s1/subagents/agent-a1.jsonl".to_string());
    let s = reduce(s, &stop, t0, false);
    assert_eq!(
        s.subagents[0].transcript.as_deref(),
        Some("/p/s1/subagents/agent-a1.jsonl")
    );
    assert_eq!(
        s.transcript.as_deref(),
        Some("/p/s1.jsonl"),
        "an event without one keeps it"
    );
}

#[test]
fn a_subagent_stop_never_makes_a_working_tab_wait() {
    let t0 = Instant::now();
    let listing = with_background(
        sub("SubagentStop", "a1", Some("Explore"), None),
        vec![task("subagent", Some("Plan"))],
    );
    let s = reduce(delegating(t0), &listing, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert!(
        s.background.is_empty(),
        "no Stop ended the turn: {:?}",
        s.background
    );
    let emptying = with_background(sub("SubagentStop", "a2", Some("Plan"), None), Vec::new());
    let s = reduce(s, &emptying, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.pending, None, "no Done flip without a Stop");
}

#[test]
fn a_tab_waiting_on_background_work_never_goes_done_on_its_own() {
    let t0 = Instant::now();
    let s = waiting(t0);
    // long after any debounce the tab is still Working, with nothing pending
    let later = tick(s.clone(), t0 + Duration::from_secs(60));
    assert_eq!(later.phase, AgentPhase::Working);
    assert_eq!(later.pending, None);
    // the same on an active tab: Working, not Idle
    let stop = with_background(e("Stop"), vec![task("subagent", Some("Explore"))]);
    let active = reduce(AgentState::new(AgentPhase::Working), &stop, t0, true);
    assert_eq!(active.phase, AgentPhase::Working);
    assert_eq!(active.pending, None);
    // activation does not end the wait either
    assert_eq!(s.on_activate().phase, AgentPhase::Working);
}

#[test]
fn at_most_as_many_children_as_listed_per_agent_type() {
    let t0 = Instant::now();
    let mut s = reduce(
        AgentState::default(),
        &tool("PreToolUse", "Task"),
        t0,
        false,
    );
    for id in ["e1", "e2", "p1"] {
        let kind = if id.starts_with('e') {
            Some("Explore")
        } else {
            Some("Plan")
        };
        s = reduce(s, &sub("SubagentStart", id, kind, None), t0, false);
    }
    // one Explore and one Plan still listed: the newest Explore (e2) stays, e1 goes
    let stop = with_background(
        e("Stop"),
        vec![
            task("subagent", Some("Explore")),
            task("subagent", Some("Plan")),
        ],
    );
    let s = reduce(s, &stop, t0, false);
    assert_eq!(child_ids(&s), ["e2", "p1"]);
    // a background list without sub-agents clears them all and ends the wait: only
    // sub-agent tasks hold the tab Working (SPEC §3.12.2)
    let s = reduce(
        waiting(t0),
        &with_background(e("Stop"), vec![task("shell", None)]),
        t0,
        false,
    );
    assert!(s.subagents.is_empty());
    assert_eq!(s.pending.map(|p| p.to), Some(AgentPhase::Done));
    // internal agents report no agent_type on both sides: they match
    let s = reduce(
        AgentState::default(),
        &sub("SubagentStart", "x1", None, None),
        t0,
        false,
    );
    assert_eq!(s.subagents[0].kind, None);
    let stop = with_background(e("Stop"), vec![task("subagent", None)]);
    assert_eq!(child_ids(&reduce(s, &stop, t0, false)), ["x1"]);
}

#[test]
fn the_last_background_task_ending_finishes_the_turn() {
    let t0 = Instant::now();
    let s = waiting(t0);
    let t1 = t0 + Duration::from_secs(5);
    // the last listed sub-agent stops and nothing else is in flight: like a Stop
    let done = sub("SubagentStop", "a1", Some("Explore"), None);
    let s = reduce(s, &done, t1, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.pending.map(|p| p.to), Some(AgentPhase::Done));
    assert_eq!(s.next_deadline(), Some(t1 + DEBOUNCE));
    assert!(s.background.is_empty());
    // the child keeps its done dot until its own linger ends
    assert_eq!(child_ids(&s), ["a1"]);
    assert_eq!(s.subagents[0].phase, AgentPhase::Done);
    let resolved = tick(s, t1 + DEBOUNCE);
    assert_eq!(resolved.phase, AgentPhase::Done);
    assert_eq!(resolved.next_deadline(), Some(t1 + SUBAGENT_LINGER));
    assert!(tick(resolved, t1 + SUBAGENT_LINGER).subagents.is_empty());
    // on an active tab the wait ends in Idle
    let active = reduce(waiting(t0), &done, t1, true);
    assert_eq!(tick(active, t1 + DEBOUNCE).phase, AgentPhase::Idle);
}

#[test]
fn subagent_stop_with_work_left_keeps_waiting_and_updates_the_list() {
    let t0 = Instant::now();
    let s = waiting(t0);
    // when a1 stops the parent's list still names a Plan task (one started outside the
    // hook stream): the wait goes on with the new list
    let stop = with_background(
        sub("SubagentStop", "a1", Some("Explore"), None),
        vec![task("subagent", Some("Plan"))],
    );
    let s = reduce(s, &stop, t0 + Duration::from_secs(1), false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.pending, None);
    assert_eq!(s.background, vec![task("subagent", Some("Plan"))]);
    assert_eq!(child_ids(&s), ["a1"]);
    assert_eq!(s.subagents[0].phase, AgentPhase::Done);
}

#[test]
fn subagent_stop_alone_never_ends_a_tab_working_on_its_own() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::default(),
        &tool("PreToolUse", "Edit"),
        t0,
        false,
    );
    let stop = with_background(sub("SubagentStop", "a1", None, None), Vec::new());
    let after = reduce(s.clone(), &stop, t0, false);
    assert_eq!(after.phase, AgentPhase::Working);
    assert_eq!(after.pending, None);
    assert_eq!(after.background, Vec::new());
    assert_eq!(after.last_tool, s.last_tool);
    // a stray SubagentStop with work listed does not wake an idle tab; a shell task is
    // not a wait, so it is not kept as the background list either
    let idle = reduce(
        AgentState::default(),
        &with_background(
            sub("SubagentStop", "a1", None, None),
            vec![task("shell", None)],
        ),
        t0,
        false,
    );
    assert_eq!(idle.phase, AgentPhase::Idle);
    assert!(idle.background.is_empty());
}

/// A long-lived shell task (a dev server) in a Stop's list must not keep the tab Working
/// forever: only sub-agent tasks hold the turn (SPEC §3.12.2).
#[test]
fn a_shell_task_never_keeps_the_tab_working() {
    let t0 = Instant::now();
    let stop = with_background(e("Stop"), vec![task("shell", None), task("monitor", None)]);
    let s = reduce(AgentState::new(AgentPhase::Working), &stop, t0, false);
    assert_eq!(s.pending.map(|p| p.to), Some(AgentPhase::Done));
    assert!(s.background.is_empty() && s.subagents.is_empty());
    assert_eq!(tick(s, t0 + DEBOUNCE).phase, AgentPhase::Done);
    // on an active tab the same Stop ends in Idle through the debounce
    let active = reduce(AgentState::new(AgentPhase::Working), &stop, t0, true);
    assert_eq!(tick(active, t0 + DEBOUNCE).phase, AgentPhase::Idle);
    // a waiting tab whose last sub-agent stops while a shell task keeps running is
    // done with its turn: the wait ends exactly like a Stop with an empty list
    let last = with_background(
        sub("SubagentStop", "a1", Some("Explore"), None),
        vec![task("shell", None)],
    );
    let s = reduce(waiting(t0), &last, t0 + Duration::from_secs(1), false);
    assert_eq!(s.pending.map(|p| p.to), Some(AgentPhase::Done));
    assert!(s.background.is_empty());
    assert_eq!(
        tick(s, t0 + Duration::from_secs(1) + DEBOUNCE).phase,
        AgentPhase::Done
    );
    // a mixed list still holds the turn, and keeps the whole list for the subtitle
    let mixed = with_background(
        e("Stop"),
        vec![task("shell", None), task("subagent", Some("Explore"))],
    );
    let s = reduce(AgentState::new(AgentPhase::Working), &mixed, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.pending, None);
    assert_eq!(s.background, mixed.background);
}

/// A `SessionStart` that continues the session keeps the turn and the sub-agents: a
/// compaction always, a resume only while a turn is running (SPEC §7.4).
#[test]
fn a_continuing_session_start_keeps_the_turn_and_its_children() {
    let t0 = Instant::now();
    let mut compact = e("SessionStart");
    compact.source = Some("compact".into());
    let before = waiting(t0);
    assert_eq!(child_ids(&before), ["a1"]);
    let s = reduce(before.clone(), &compact, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(child_ids(&s), ["a1"]);
    assert_eq!(s.background, before.background);
    // a resume while the turn runs keeps it too ...
    let mut resume = e("SessionStart");
    resume.source = Some("resume".into());
    let s = reduce(before.clone(), &resume, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(child_ids(&s), ["a1"]);
    // ... but a resume at rest starts a new session, like a startup or a clear
    let mut done = before;
    done.phase = AgentPhase::Done;
    done.background = Vec::new();
    let s = reduce(done, &resume, t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert!(s.subagents.is_empty());
    let mut startup = e("SessionStart");
    startup.source = Some("startup".into());
    let s = reduce(waiting(t0), &startup, t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert!(s.subagents.is_empty() && s.background.is_empty());
    // a compaction carries the newest title like any SessionStart
    let mut named = compact;
    named.session_title = Some("After compaction".into());
    assert_eq!(
        reduce(waiting(t0), &named, t0, false)
            .session_title
            .as_deref(),
        Some("After compaction")
    );
}

#[test]
fn new_activity_clears_the_background_list() {
    let t0 = Instant::now();
    let s = reduce(
        waiting(t0),
        &tool("PreToolUse", "Edit"),
        t0 + Duration::from_secs(1),
        false,
    );
    assert_eq!(s.phase, AgentPhase::Working);
    assert!(s.background.is_empty());
    assert_eq!(s.last_tool.as_deref(), Some("Edit"));
    // the wait was over already, so a later SubagentStop with an empty list changes nothing
    let s = reduce(
        s,
        &sub("SubagentStop", "a1", None, None),
        t0 + Duration::from_secs(2),
        false,
    );
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.pending, None);
    // an interrupt ends the wait too
    let interrupted = reduce(waiting(t0), &e("Interrupt"), t0, false);
    assert_eq!(interrupted.phase, AgentPhase::Idle);
    assert!(interrupted.background.is_empty() && interrupted.subagents.is_empty());
    // SessionEnd resets everything, including the list
    let mut ended = waiting(t0);
    ended.crons = 3;
    assert_eq!(
        reduce(ended, &e("SessionEnd"), t0, false),
        AgentState::default()
    );
}

#[test]
fn stop_without_background_work_behaves_as_before() {
    let t0 = Instant::now();
    let s = waiting(t0);
    let mut stop = e("Stop");
    stop.crons = Some(2);
    let s = reduce(s, &stop, t0 + Duration::from_secs(1), false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.pending.map(|p| p.to), Some(AgentPhase::Done));
    assert!(s.background.is_empty() && s.subagents.is_empty());
    // scheduled crons are recorded but never keep the tab Working
    assert_eq!(s.crons, 2);
    assert_eq!(
        tick(s, t0 + Duration::from_secs(1) + DEBOUNCE).phase,
        AgentPhase::Done
    );
    // a Stop as the very first event with a cron list: Done, as before
    let mut first = e("Stop");
    first.crons = Some(1);
    assert_eq!(
        reduce(AgentState::default(), &first, t0, false).phase,
        AgentPhase::Done
    );
}

#[test]
fn background_subtitle_names_one_kind_or_counts_the_rest() {
    assert_eq!(background_label(&[]), None);
    assert_eq!(
        background_label(&[task("subagent", Some("Explore"))]).as_deref(),
        Some("Background: subagent")
    );
    assert_eq!(
        background_label(&[task("subagent", None), task("subagent", Some("Plan"))]).as_deref(),
        Some("Background: subagent")
    );
    assert_eq!(
        background_label(&[
            task("subagent", None),
            task("shell", None),
            task("monitor", None)
        ])
        .as_deref(),
        Some("Background: 3 tasks")
    );
    assert_eq!(
        background_label(&[task("shell", None)]).as_deref(),
        Some("Background: shell")
    );
}

/// `PostToolUseFailure` with `is_interrupt: true`.
fn aborted_tool() -> AgentEvent {
    let mut abort = tool("PostToolUseFailure", "Bash");
    abort.is_interrupt = Some(true);
    abort
}

#[test]
fn an_aborted_tool_is_not_progress() {
    let t0 = Instant::now();
    // from idle: nothing starts
    let s = reduce(AgentState::default(), &aborted_tool(), t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert_eq!(s.last_tool, None);
    assert_eq!(s.kind, AgentKind::Claude, "any event still marks the tab");
    // while waiting on background work with a child: ends like an interrupt, keeps the session
    let mut s = waiting(t0);
    s.session_title = Some("Auth refactor".into());
    let s = reduce(s, &aborted_tool(), t0, false);
    assert_eq!(s.phase, AgentPhase::Idle);
    assert_eq!(s.pending, None);
    assert!(s.subagents.is_empty() && s.background.is_empty());
    assert_eq!(s.session_title.as_deref(), Some("Auth refactor"));
}

#[test]
fn an_ordinary_tool_failure_is_still_activity() {
    let t0 = Instant::now();
    let failed = reduce(
        AgentState::default(),
        &tool("PostToolUseFailure", "Bash"),
        t0,
        false,
    );
    assert_eq!(failed.phase, AgentPhase::Working);
    assert_eq!(failed.last_tool.as_deref(), Some("Bash"));
    // explicit false too
    let mut not_abort = tool("PostToolUseFailure", "Bash");
    not_abort.is_interrupt = Some(false);
    assert_eq!(
        reduce(AgentState::default(), &not_abort, t0, false).phase,
        AgentPhase::Working
    );
}

#[test]
fn an_aborted_tool_inside_a_sub_agent_finishes_the_child() {
    let t0 = Instant::now();
    let s = reduce(
        AgentState::new(AgentPhase::Working),
        &sub("SubagentStart", "a1", Some("Explore"), None),
        t0,
        false,
    );
    let mut inside = sub("PostToolUseFailure", "a1", Some("Explore"), Some("Bash"));
    inside.is_interrupt = Some(true);
    let s = reduce(s, &inside, t0, false);
    assert_eq!(s.phase, AgentPhase::Working);
    assert_eq!(s.subagents[0].phase, AgentPhase::Done);
}
