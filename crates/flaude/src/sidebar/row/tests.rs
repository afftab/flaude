//! Unit tests for the sidebar row view model.

use super::*;

fn visual() -> RowVisual {
    RowVisual {
        window_key: true,
        ..RowVisual::default()
    }
}

#[test]
fn home_abbreviation() {
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        assert_eq!(abbreviate_home(&home), "~");
        assert_eq!(abbreviate_home(&home.join("code/x")), "~/code/x");
    }
    assert_eq!(
        abbreviate_home(Path::new("/tmp/elsewhere")),
        "/tmp/elsewhere"
    );
}

#[test]
fn exited_tab_shows_error_dot() {
    let mut tab = Tab::new(TabId::new(), "/tmp".into());
    assert_eq!(status_kind(&tab), None);
    tab.status = TabStatus::Done;
    assert_eq!(status_kind(&tab), Some(StatusKind::Done));
    tab.exited = Some(1);
    assert_eq!(status_kind(&tab), Some(StatusKind::Error));
}

#[test]
fn a_worker_jobs_state_is_the_row_mark() {
    // SPEC §3.19.6: running (and the about-to-run pending) the working ring, done the
    // finished mark, failed and lost the failed badge. The mark mirrors the folder, so it
    // stays whatever the tab's own status does.
    let mut tab = Tab::new(TabId::new(), "/tmp".into());
    tab.job_state = Some(JobState::Pending);
    assert_eq!(status_kind(&tab), Some(StatusKind::Working));
    tab.job_state = Some(JobState::Running);
    assert_eq!(status_kind(&tab), Some(StatusKind::Working));
    tab.job_state = Some(JobState::Done(0));
    assert_eq!(status_kind(&tab), Some(StatusKind::Done));
    tab.job_state = Some(JobState::Failed(3));
    assert_eq!(status_kind(&tab), Some(StatusKind::Attention));
    tab.job_state = Some(JobState::Lost);
    assert_eq!(status_kind(&tab), Some(StatusKind::Attention));
    // The job mark wins over the tab's own status.
    tab.status = TabStatus::Done;
    assert_eq!(status_kind(&tab), Some(StatusKind::Attention));
}

fn tab_with(
    kind: AgentKind,
    phase: AgentPhase,
    tool: Option<&str>,
    awaiting: Option<Awaiting>,
    cwd: &str,
) -> Tab {
    let mut tab = Tab::new(TabId::new(), std::path::PathBuf::from(cwd));
    tab.agent = AgentInfo {
        kind,
        phase,
        session_title: None,
        last_tool: tool.map(str::to_owned),
        awaiting,
        subagents: Vec::new(),
        background: Vec::new(),
        transcript: None,
    };
    tab
}

fn background_tab(tasks: Vec<BackgroundTask>) -> Tab {
    let mut tab = tab_with(
        AgentKind::Claude,
        AgentPhase::Working,
        Some("Task"),
        None,
        "/r/api",
    );
    tab.agent.background = tasks;
    tab
}

#[test]
fn tool_names_map_to_activity_labels() {
    let grouped = [
        (
            &["Edit", "MultiEdit", "Write", "NotebookEdit"][..],
            "Editing",
        ),
        (&["Read"][..], "Reading"),
        (&["Bash"][..], "Running command"),
        (&["Grep", "Glob"][..], "Searching"),
        (&["Task"][..], "Delegating"),
        (&["WebFetch", "WebSearch"][..], "Browsing"),
    ];
    for (tools, label) in grouped {
        for tool in tools {
            assert_eq!(activity_label(tool), label, "{tool}");
        }
    }
    // unknown tools show their own (capped) name, never their arguments
    assert_eq!(activity_label("Fetch"), "Fetch");
    let long = "x".repeat(30);
    assert_eq!(activity_label(&long), "x".repeat(24));
}

#[test]
fn subtitles_follow_the_agent_phase() {
    let working = tab_with(
        AgentKind::Claude,
        AgentPhase::Working,
        Some("Edit"),
        None,
        "/r/api",
    );
    assert_eq!(agent_subtitle(&working.agent).as_deref(), Some("Editing"));
    let thinking = tab_with(AgentKind::Claude, AgentPhase::Working, None, None, "/r/api");
    assert_eq!(agent_subtitle(&thinking.agent).as_deref(), Some("Thinking"));
    let permission = tab_with(
        AgentKind::Claude,
        AgentPhase::NeedsInput,
        Some("Bash"),
        Some(Awaiting::Permission),
        "/r/api",
    );
    assert_eq!(
        agent_subtitle(&permission.agent).as_deref(),
        Some("Permission: Bash")
    );
    let notified = tab_with(
        AgentKind::Claude,
        AgentPhase::NeedsInput,
        None,
        Some(Awaiting::Notice),
        "/r/api",
    );
    assert_eq!(
        agent_subtitle(&notified.agent).as_deref(),
        Some("Waiting for you")
    );
    // done and idle fall back to the path
    for phase in [AgentPhase::Idle, AgentPhase::Done] {
        let tab = tab_with(AgentKind::Claude, phase, Some("Edit"), None, "/r/api");
        assert_eq!(agent_subtitle(&tab.agent), None);
    }
}

#[test]
fn background_work_replaces_the_activity_label() {
    let one = background_tab(vec![BackgroundTask {
        kind: "subagent".into(),
        agent_type: Some("Explore".into()),
    }]);
    assert_eq!(
        agent_subtitle(&one.agent).as_deref(),
        Some("Background: subagent")
    );
    let (text, mode) = subtitle_parts(&one);
    assert_eq!(text, "Background: subagent");
    assert_eq!(mode, NSLineBreakMode::ByTruncatingTail);
    let mixed = background_tab(vec![
        BackgroundTask {
            kind: "subagent".into(),
            agent_type: None,
        },
        BackgroundTask {
            kind: "shell".into(),
            agent_type: None,
        },
        BackgroundTask {
            kind: "monitor".into(),
            agent_type: None,
        },
    ]);
    assert_eq!(
        agent_subtitle(&mixed.agent).as_deref(),
        Some("Background: 3 tasks")
    );
    // a waiting tab that needs input shows the permission, not the background work
    let mut permission = background_tab(vec![BackgroundTask {
        kind: "shell".into(),
        agent_type: None,
    }]);
    permission.agent.phase = AgentPhase::NeedsInput;
    permission.agent.awaiting = Some(Awaiting::Permission);
    assert_eq!(
        agent_subtitle(&permission.agent).as_deref(),
        Some("Permission: Task")
    );
    // the setting that hides activity labels hides this one too
    theme::set_layout(theme::Layout {
        agent_activity: false,
        ..theme::layout()
    });
    assert_eq!(subtitle_parts(&one).0, "/r/api");
    theme::set_layout(theme::Layout::default());
}

#[test]
fn subtitle_parts_pick_text_and_truncation() {
    let working = tab_with(
        AgentKind::Claude,
        AgentPhase::Working,
        Some("Read"),
        None,
        "/r/api",
    );
    let (text, mode) = subtitle_parts(&working);
    assert_eq!(text, "Reading");
    assert_eq!(mode, NSLineBreakMode::ByTruncatingTail);
    let idle = tab_with(AgentKind::Shell, AgentPhase::Idle, None, None, "/r/api");
    let (text, mode) = subtitle_parts(&idle);
    assert_eq!(text, "/r/api");
    assert_eq!(mode, NSLineBreakMode::ByTruncatingHead);
}

#[test]
fn agent_activity_setting_hides_labels() {
    let working = tab_with(
        AgentKind::Claude,
        AgentPhase::Working,
        Some("Edit"),
        None,
        "/r/api",
    );
    theme::set_layout(theme::Layout {
        agent_activity: false,
        ..theme::layout()
    });
    let (text, mode) = subtitle_parts(&working);
    assert_eq!(text, "/r/api");
    assert_eq!(mode, NSLineBreakMode::ByTruncatingHead);
    theme::set_layout(theme::Layout::default());
}

#[test]
fn fill_priority_is_pressed_selected_hover() {
    let theme = theme::Theme::default();
    let mut row = visual();
    assert_eq!(row.fill(&theme), Rgba::CLEAR);
    row.hover = true;
    assert_eq!(row.fill(&theme), theme.fill_hover);
    row.selected = true;
    assert_eq!(row.fill(&theme), theme.fill_selected);
    row.pressed = true;
    assert_eq!(row.fill(&theme), theme.fill_pressed);
}

#[test]
fn selection_dims_when_window_is_not_key() {
    let theme = theme::Theme::default();
    let row = RowVisual {
        selected: true,
        window_key: false,
        ..RowVisual::default()
    };
    assert_eq!(row.fill(&theme), theme.fill_selected_inactive);
}

/// A second line has to say something (SPEC §3.4.1): agent activity, or a folder that is
/// not already the title. Compact mode and a hidden path never have one.
#[test]
fn a_second_line_needs_something_to_say() {
    let layout = theme::Layout::default();
    let mut shell = tab_with(AgentKind::Shell, AgentPhase::Idle, None, None, "/code/web");
    shell.custom_title = Some("web".to_string());
    assert!(!has_second_line(&shell, &layout), "the folder is the title");
    shell.custom_title = Some("WEB".to_string());
    assert!(!has_second_line(&shell, &layout), "case does not matter");
    shell.custom_title = Some("storefront".to_string());
    assert!(
        has_second_line(&shell, &layout),
        "a different name shows the folder"
    );

    let mut working = tab_with(
        AgentKind::Claude,
        AgentPhase::Working,
        Some("Edit"),
        None,
        "/code/web",
    );
    working.custom_title = Some("web".to_string());
    assert!(
        has_second_line(&working, &layout),
        "activity earns the line"
    );
    let quiet = theme::Layout {
        agent_activity: false,
        ..layout
    };
    assert!(
        !has_second_line(&working, &quiet),
        "activity labels switched off"
    );
    let compact = theme::Layout {
        compact: true,
        ..layout
    };
    assert!(!has_second_line(&working, &compact));
    let no_path = theme::Layout {
        show_path: false,
        ..layout
    };
    assert!(!has_second_line(&shell, &no_path));
}

#[test]
fn a_title_that_is_the_printed_path_adds_nothing_either() {
    // The default title of a plain shell is its abbreviated path (SPEC §3.8.1).
    let layout = theme::Layout::default();
    let mut tab = tab_with(AgentKind::Shell, AgentPhase::Idle, None, None, "/code/web");
    tab.custom_title = Some("/code/web".to_string());
    assert!(!has_second_line(&tab, &layout));
    tab.custom_title = Some("/code/api".to_string());
    assert!(
        has_second_line(&tab, &layout),
        "a different path is information"
    );
}

#[test]
fn the_root_directory_has_no_folder_name_to_compare() {
    let mut tab = tab_with(AgentKind::Shell, AgentPhase::Idle, None, None, "/");
    tab.custom_title = Some("root".to_string());
    assert!(has_second_line(&tab, &theme::Layout::default()));
}
