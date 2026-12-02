//! Unit tests for the debug-input script parser.

use super::*;

fn parse(text: &str) -> Vec<Command> {
    parse_script(text).expect("valid script")
}

fn parse_err(text: &str) -> ParseError {
    parse_script(text).expect_err("invalid script")
}

#[test]
fn parses_the_menu_validation_command() {
    let commands = parse("expect-menu-enabled \"Window\" \"Move Tab Up\" false\n");
    assert_eq!(
        commands,
        vec![Command::ExpectMenuEnabled {
            menu: "Window".to_string(),
            item: "Move Tab Up".to_string(),
            enabled: false
        }]
    );
    assert!(parse_err("expect-menu-enabled \"Window\" \"x\"\n").line == 1);
}

#[test]
fn parses_the_find_pill_commands() {
    let commands = parse("expect-find shown\nexpect-find-text \"\"\nexpect-find-searches 0\n");
    assert_eq!(
        commands,
        vec![
            Command::ExpectFind(WindowState::Shown),
            Command::ExpectFindText(String::new()),
            Command::ExpectFindSearches(0)
        ]
    );
    assert!(parse_err("expect-find\n").line == 1);
}

#[test]
fn parses_the_secure_input_commands() {
    let commands = parse("secure-input 1 on\nexpect-secure-wanted 0 on\nexpect-secure-input off\n");
    assert_eq!(
        commands,
        vec![
            Command::SecureInput { tab: 1, on: true },
            Command::ExpectSecureWanted {
                tab: 0,
                wanted: true
            },
            Command::ExpectSecureInput(false)
        ]
    );
    assert!(parse_err("secure-input 1\n").line == 1);
    assert!(parse_err("expect-secure-wanted 0 maybe\n").line == 1);
}

#[test]
fn parses_the_open_url_commands() {
    let commands = parse("open-url \"file:///tmp/a b.pdf\"\nexpect-open-url 1\n");
    assert_eq!(
        commands,
        vec![
            Command::OpenUrl {
                url: "file:///tmp/a b.pdf".to_string()
            },
            Command::ExpectOpenUrl(1)
        ]
    );
    assert!(parse_err("open-url\n").line == 1);
    assert!(parse_err("expect-open-url\n").line == 1);
}

#[test]
fn parses_expect_opened() {
    let commands = parse("expect-opened open config.toml\nexpect-opened reveal /tmp\n");
    assert_eq!(
        commands,
        vec![
            Command::ExpectOpened {
                kind: "open",
                needle: "config.toml".to_string()
            },
            Command::ExpectOpened {
                kind: "reveal",
                needle: "/tmp".to_string()
            }
        ]
    );
    assert!(parse_err("expect-opened\n").line == 1);
    assert!(parse_err("expect-opened open\n").line == 1);
    assert!(parse_err("expect-opened beep /tmp/x\n").line == 1);
    assert!(parse_err("expect-opened open a b\n").line == 1);
}

#[test]
fn parses_the_hook_and_notification_commands() {
    let commands = parse("agent-event Notification\nexpect-notify 2\n");
    assert_eq!(
        commands,
        vec![
            Command::AgentEvent {
                event: "Notification".to_string()
            },
            Command::ExpectNotifications(2)
        ]
    );
    // both take exactly one argument
    assert!(parse_err("agent-event\n").line == 1);
    assert!(
        parse_err("expect-notify many\n")
            .message
            .contains("bad count")
    );
    let commands = parse("expect-notify-delivered 1\nexpect-badge 2\n");
    assert_eq!(
        commands,
        vec![Command::ExpectDelivered(1), Command::ExpectBadge(2)]
    );
    assert!(parse_err("expect-badge x\n").message.contains("bad count"));
    let commands = parse("expect-switch settings.compact off\n");
    assert_eq!(
        commands,
        vec![Command::ExpectSwitch {
            identifier: "settings.compact".into(),
            state: SwitchState::Off
        }]
    );
    assert!(parse_err("expect-switch settings.compact\n").line == 1);
    assert!(
        parse_err("expect-switch a b\n")
            .message
            .contains("unknown switch")
    );
}

#[test]
fn parses_wait_and_mouse_commands() {
    let commands = parse(
        "# leading comment\nwait 250\nclick 10 20\nclick 10 20 2\nrightclick 5.5 6\nmove 1 2\ndrag 1 2 3 4\n",
    );
    assert_eq!(
        commands,
        vec![
            Command::Wait(250),
            Command::Click {
                x: 10.0,
                y: 20.0,
                count: 1
            },
            Command::Click {
                x: 10.0,
                y: 20.0,
                count: 2
            },
            Command::RightClick { x: 5.5, y: 6.0 },
            Command::Move { x: 1.0, y: 2.0 },
            Command::Drag {
                x1: 1.0,
                y1: 2.0,
                x2: 3.0,
                y2: 4.0
            },
        ]
    );
}

#[test]
fn parses_key_and_type_commands() {
    let commands = parse("key cmd+shift+r\nkey return\ntype hello\n");
    assert_eq!(
        commands,
        vec![
            Command::Key(Chord {
                command: true,
                shift: true,
                option: false,
                control: false,
                key: Key::Char('r'),
            }),
            Command::Key(Chord {
                command: false,
                shift: false,
                option: false,
                control: false,
                key: Key::Named("return".to_string()),
            }),
            Command::Type("hello".to_string()),
        ]
    );
}

#[test]
fn parses_click_targets_and_menu_items() {
    let commands = parse(
        "click-row 0\nclick-row 1 2\nclick-title 2\nclick-title 0 2\nmenu-item \"Shell\" \"Rename Tab\"\n",
    );
    assert_eq!(
        commands,
        vec![
            Command::ClickRow { row: 0, count: 1 },
            Command::ClickRow { row: 1, count: 2 },
            Command::ClickTitle { tab: 2, count: 1 },
            Command::ClickTitle { tab: 0, count: 2 },
            Command::MenuItem {
                menu: "Shell".to_string(),
                item: "Rename Tab".to_string(),
            },
        ]
    );
}

#[test]
fn parses_the_pin_and_colour_commands() {
    let commands = parse(
        "rename-tab 0 \"alpha\"\nexpect-pinned 1 true\nexpect-pinned 0 false\nexpect-tab-color 2 5\nexpect-tab-order \"alpha\" \"beta\" \"gamma\"\n",
    );
    assert_eq!(
        commands,
        vec![
            Command::RenameTab {
                tab: 0,
                text: "alpha".to_string(),
            },
            Command::ExpectPinned {
                tab: 1,
                pinned: true
            },
            Command::ExpectPinned {
                tab: 0,
                pinned: false
            },
            Command::ExpectTabColor { tab: 2, slot: 5 },
            Command::ExpectTabOrder {
                titles: vec!["alpha".into(), "beta".into(), "gamma".into()]
            },
        ]
    );
    // a slot outside the palette, a missing title and a bad boolean are errors
    assert!(
        parse_err("expect-tab-color 0 8\n")
            .message
            .contains("palette")
    );
    assert!(parse_err("expect-tab-order\n").message.contains("title"));
    assert!(
        parse_err("expect-pinned 0 maybe\n")
            .message
            .contains("boolean")
    );
}

#[test]
fn parses_resize_and_dot_placement() {
    assert_eq!(
        parse("resize-window 900.5 600\n"),
        vec![Command::ResizeWindow {
            width: 900.5,
            height: 600.0
        }]
    );
    assert_eq!(
        parse("expect-header-dot-before-title\n"),
        vec![Command::ExpectHeaderDotPlaced]
    );
    assert!(
        parse_err("resize-window 900")
            .message
            .contains("resize-window")
    );
}

#[test]
fn parses_expect_banner() {
    assert_eq!(
        parse("expect-banner \"Process exited\"\n"),
        vec![Command::ExpectBanner("Process exited".to_string())]
    );
    assert_eq!(
        parse("expect-banner \"\"\n"),
        vec![Command::ExpectBanner(String::new())]
    );
}

#[test]
fn parses_the_agent_kind_commands() {
    let commands = parse("set-agent-kind 2 codex\nexpect-agent-kind 0 gemini\n");
    assert_eq!(
        commands,
        vec![
            Command::SetAgentKind {
                tab: 2,
                kind: AgentKind::Codex
            },
            Command::ExpectAgentKind {
                tab: 0,
                kind: AgentKind::Gemini
            },
        ]
    );
    // every protocol name parses, and a typo is an error
    for name in [
        "shell",
        "claude",
        "codex",
        "gemini",
        "opencode",
        "aider",
        "amp",
        "prime-agent",
        "other",
    ] {
        assert!(parse(&format!("set-agent-kind 0 {name}\n")).len() == 1);
    }
    assert!(
        parse_err("set-agent-kind 0 codexx\n")
            .message
            .contains("unknown agent kind")
    );
    assert!(parse_err("set-agent-kind 0\n").line == 1);
}

#[test]
fn parses_the_worker_job_commands() {
    let commands = parse(
        "job-fake 1 running\njob-fake 2 done\njob-fake 3 failed\njob-fake 4 lost\nexpect-job-state 1 done\nexpect-job-folder 2 gone\n",
    );
    assert_eq!(
        commands,
        vec![
            Command::JobFake {
                id: 1,
                state: JobFakeState::Running
            },
            Command::JobFake {
                id: 2,
                state: JobFakeState::Done
            },
            Command::JobFake {
                id: 3,
                state: JobFakeState::Failed
            },
            Command::JobFake {
                id: 4,
                state: JobFakeState::Lost
            },
            Command::ExpectJobState {
                tab: 1,
                state: JobFakeState::Done
            },
            Command::ExpectJobFolder {
                id: 2,
                present: false
            },
        ]
    );
    assert!(
        parse_err("job-fake 1 banana\n")
            .message
            .contains("unknown job state")
    );
    assert!(parse_err("job-fake 1\n").message.contains("needs 2"));
    // `pending` is a state only the app computes: a fixture cannot write it.
    assert!(
        parse_err("job-fake 1 pending\n")
            .message
            .contains("pending is only ever computed")
    );
    assert!(
        parse("expect-job-state 1 pending\n").len() == 1,
        "the app can be in pending"
    );
    assert!(
        parse_err("expect-job-folder 1 here\n")
            .message
            .contains("unknown folder state")
    );
}

#[test]
fn parses_expect_row_editable() {
    assert_eq!(
        parse("expect-row-editable 1 false\n"),
        vec![Command::ExpectRowEditable {
            row: 1,
            editing: false
        }]
    );
    assert!(
        parse_err("expect-row-editable 1 maybe")
            .message
            .contains("maybe")
    );
}

#[test]
fn parses_hover_row() {
    assert_eq!(parse("hover-row 2\n"), vec![Command::HoverRow(2)]);
    assert!(parse_err("hover-row").message.contains("hover-row"));
    assert!(parse_err("hover-row x").message.contains("row"));
}

#[test]
fn parses_the_signal_command() {
    let commands = parse("signal TERM\nsignal HUP\n");
    assert_eq!(
        commands,
        vec![
            Command::Signal(TerminationSignal::Term),
            Command::Signal(TerminationSignal::Hup),
        ]
    );
    assert_eq!(parse_err("signal INT").line, 1);
    assert!(parse_err("signal INT").message.contains("INT"));
    assert!(parse_err("signal").message.contains("signal"));
    assert!(parse_err("signal TERM now").message.contains("signal"));
}

#[test]
fn parses_expectations_and_quit() {
    let commands = parse(
        "expect-title 0 \"renamed\"\nexpect-focus terminal\nexpect-focus field\nexpect-close 1\nexpect-tabs 2\nexpect-sidebar hidden\nquit\n",
    );
    assert_eq!(
        commands,
        vec![
            Command::ExpectTitle {
                tab: 0,
                text: "renamed".to_string(),
            },
            Command::ExpectFocus(Focus::Terminal),
            Command::ExpectFocus(Focus::Field),
            Command::ExpectCloseButton { row: 1 },
            Command::ExpectTabs(2),
            Command::ExpectSidebar(SidebarState::Hidden),
            Command::Quit,
        ]
    );
}

#[test]
fn comments_blanks_and_inline_comments() {
    assert!(parse("# nothing but a comment\n\n   \n").is_empty());
    let commands = parse("click 1 2  # trailing comment\nwait 5# tight comment");
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[1], Command::Wait(5));
}

#[test]
fn quoted_arguments_keep_spaces_and_escapes() {
    let commands = parse(r#"type "echo hi there""#);
    assert_eq!(commands, [Command::Type("echo hi there".to_string())]);
    let commands = parse(r#"menu-item "Shell" "New Tab in Directory…""#);
    assert_eq!(
        commands,
        [Command::MenuItem {
            menu: "Shell".to_string(),
            item: "New Tab in Directory…".to_string(),
        }]
    );
    let commands = parse(r#"type "quote \" and backslash \\""#);
    assert_eq!(
        commands,
        [Command::Type(r#"quote " and backslash \"#.to_string())]
    );
    // a quoted # is text, not a comment
    let commands = parse(r#"type "a # b""#);
    assert_eq!(commands, [Command::Type("a # b".to_string())]);
}

#[test]
fn chord_modifiers_and_aliases() {
    for (spec, check) in [
        ("cmd+r", (true, false, false, false)),
        ("shift+r", (false, true, false, false)),
        ("opt+r", (false, false, true, false)),
        ("alt+r", (false, false, true, false)),
        ("ctrl+r", (false, false, false, true)),
        ("control+command+r", (true, false, false, true)),
    ] {
        let c = chord(spec, 1).expect("valid chord");
        assert_eq!((c.command, c.shift, c.option, c.control), check, "{spec}");
    }
    assert!(chord("CMD+R", 1).unwrap().command);
    assert_eq!(chord("escape", 1).unwrap().key, Key::Named("escape".into()));
    assert_eq!(chord("x", 1).unwrap().key, Key::Char('x'));
}

#[test]
fn chord_errors() {
    assert!(chord("cmd+", 1).is_err(), "missing key");
    assert!(chord("", 1).is_err(), "empty");
    assert!(chord("hyper+r", 1).is_err(), "unknown modifier");
    assert!(chord("cmd++r", 1).is_err(), "empty modifier part");
}

#[test]
fn unknown_key_names_parse_but_stay_unpressable() {
    // The grammar accepts any key name; whether a real key code exists is checked by the
    // event layer when the command runs (`key ab` fails at run time, not at parse time).
    assert_eq!(
        chord("home2", 1).unwrap().key,
        Key::Named("home2".to_string())
    );
}

#[test]
fn argument_errors_carry_the_line() {
    let e = parse_err("click 1\n");
    assert_eq!(e.line, 1);
    let e = parse_err("\n\nwait x\n");
    assert_eq!(e.line, 3);
    let e = parse_err("click 1 2 3 4\n");
    assert_eq!(e.line, 1);
    assert_eq!(parse_err("quit now").line, 1);
}

#[test]
fn argument_errors_name_the_problem() {
    assert!(parse_err("click 1\n").message.contains("click"));
    assert!(parse_err("\n\nwait x\n").message.contains("ms"));
    assert!(
        parse_err("expect-focus sidebar\n")
            .message
            .contains("sidebar")
    );
    assert!(parse_err("expect-tabs\n").message.contains("expect-tabs"));
    assert!(
        parse_err("expect-sidebar collapsed\n")
            .message
            .contains("sidebar state")
    );
    assert!(parse_err("frobnicate 1\n").message.contains("frobnicate"));
    assert!(parse_err("click 0 0 0\n").message.contains("count"));
    assert!(parse_err("click-row -1\n").message.contains("row index"));
    assert!(parse_err("type\n").message.contains("text"));
}

#[test]
fn quote_errors() {
    let e = parse_err("type \"open\n");
    assert_eq!(e.line, 1);
    assert!(e.message.contains("quote"));
    let e = parse_err("type \"bad \\q escape\"\n");
    assert!(e.message.contains("escape"));
}

#[test]
fn parses_the_settings_commands() {
    let commands = parse(
        "target-window Settings\nclick-id settings.compact\nset-switch settings.compact on\nset-segment settings.mode 2\nselect-popup settings.light_theme \"Catppuccin Latte\"\nset-stepper settings.sidebar_width 200\n",
    );
    assert_eq!(
        commands,
        vec![
            Command::TargetWindow {
                title: "Settings".into()
            },
            Command::ClickId {
                identifier: "settings.compact".into()
            },
            Command::SetSwitch {
                identifier: "settings.compact".into(),
                state: SwitchState::On,
            },
            Command::SetSegment {
                identifier: "settings.mode".into(),
                index: 2,
            },
            Command::SelectPopup {
                identifier: "settings.light_theme".into(),
                title: "Catppuccin Latte".into(),
            },
            Command::SetStepper {
                identifier: "settings.sidebar_width".into(),
                value: 200.0,
            },
        ]
    );
}

#[test]
fn parses_cwd_expectation() {
    let commands = parse("expect-cwd 1 /tmp/x\n");
    assert_eq!(
        commands,
        vec![Command::ExpectCwd {
            tab: 1,
            path: "/tmp/x".into()
        }]
    );
    assert!(parse_script("expect-cwd 0\n").is_err());
    assert!(parse_script("expect-cwd x /tmp\n").is_err());
}

#[test]
fn parses_the_activity_expectations() {
    let commands = parse("expect-samples 0 0\nexpect-activity tab1.cpu 60 140\n");
    assert_eq!(
        commands,
        vec![
            Command::ExpectSamples { min: 0, max: 0 },
            Command::ExpectActivity {
                field: "tab1.cpu".into(),
                min: 60.0,
                max: 140.0,
            },
        ]
    );
    assert!(
        parse_err("expect-samples 2 1")
            .message
            .contains("above max")
    );
    assert!(
        parse_err("expect-samples 1")
            .message
            .contains("expect-samples")
    );
    assert!(
        parse_err("expect-activity app.cpu 1")
            .message
            .contains("argument")
    );
    assert!(
        parse_err("expect-activity app.cpu x 2")
            .message
            .contains("min")
    );
}

#[test]
fn parses_the_settings_expectations() {
    let commands = parse(
        "expect-config sidebar.compact true\nexpect-config appearance.mode \"dark\"\nexpect-config-text \"not toml\"\nexpect-override-theme none\nexpect-theme-bg \"#1e1e2e\"\nexpect-appearance dark\nexpect-window Settings shown\nexpect-key-window Settings\n",
    );
    assert_eq!(commands.len(), 8);
    assert!(matches!(
        commands[1],
        Command::ExpectConfig {
            ref key,
            ref value
        } if key == "appearance.mode" && value == "dark"
    ));
    assert!(matches!(commands[3], Command::ExpectOverrideTheme { ref line } if line == "none"));
    assert!(
        matches!(commands[6], Command::ExpectWindow { ref title, state: WindowState::Shown } if title == "Settings")
    );
}

#[test]
fn parses_the_notice_expectation() {
    let commands = parse("expect-notice \"hello world\"\nexpect-notice \"\"\n");
    assert_eq!(commands.len(), 2);
    assert!(matches!(
        commands[0],
        Command::ExpectNotice { ref text } if text == "hello world"
    ));
    assert!(matches!(
        commands[1],
        Command::ExpectNotice { ref text } if text.is_empty()
    ));
}

#[test]
fn parses_the_surface_scheme_expectation() {
    let commands = parse("expect-surface-scheme 0 light\nexpect-surface-scheme 1 dark\n");
    assert_eq!(commands.len(), 2);
    assert!(matches!(
        commands[0],
        Command::ExpectSurfaceScheme {
            tab: 0,
            dark: false
        }
    ));
    assert!(matches!(
        commands[1],
        Command::ExpectSurfaceScheme { tab: 1, dark: true }
    ));
    let error = parse_err("expect-surface-scheme 0 dim").message;
    assert!(error.contains("unknown scheme"));
    let error = parse_err("expect-surface-scheme x light").message;
    assert!(error.contains("bad tab index"));
}

#[test]
fn parses_the_control_expectations() {
    let commands = parse(
        "expect-enabled settings.compact false\nexpect-row-height 28\nexpect-frame settings.mode 248 72 252 24\n",
    );
    assert_eq!(commands.len(), 3);
    assert!(
        matches!(commands[0], Command::ExpectEnabled { ref identifier, enabled: false } if identifier == "settings.compact")
    );
    assert!(
        matches!(commands[1], Command::ExpectRowHeight { points } if (points - 28.0).abs() < f64::EPSILON)
    );
    assert!(matches!(
        commands[2],
        Command::ExpectFrame { ref identifier, x, y, w, h }
            if identifier == "settings.mode" && x == 248.0 && y == 72.0 && w == 252.0 && h == 24.0
    ));
}

#[test]
fn the_sub_agent_viewer_commands_parse() {
    let commands = parse_script(
        "subagent-start a1 Explore $HOME/p/s1.jsonl\nopen-subagent 0 0\nexpect-viewer shown\nexpect-viewer-text \"TASK\"",
    )
    .unwrap();
    assert_eq!(
        commands[0],
        Command::SubagentStart {
            id: "a1".into(),
            kind: "Explore".into(),
            transcript: Some("$HOME/p/s1.jsonl".into())
        }
    );
    assert_eq!(commands[1], Command::OpenSubagent { tab: 0, index: 0 });
    assert_eq!(commands[2], Command::ExpectViewer { shown: true });
    assert_eq!(
        commands[3],
        Command::ExpectViewerText {
            text: "TASK".into()
        }
    );
    assert!(parse_script("subagent-start a1").is_err());
    assert!(parse_script("expect-viewer maybe").is_err());
}

#[test]
fn expect_hooks_parses() {
    assert_eq!(
        parse_script("expect-hooks installed").unwrap(),
        vec![Command::ExpectHooks { installed: true }]
    );
    assert_eq!(
        parse_script("expect-hooks missing").unwrap(),
        vec![Command::ExpectHooks { installed: false }]
    );
    assert!(parse_script("expect-hooks maybe").is_err());
    assert!(parse_script("expect-hooks").is_err());
}

#[test]
fn sample_marks_parse() {
    let commands = parse_script("mark-samples\nexpect-samples-since 0 2").unwrap();
    assert_eq!(commands[0], Command::MarkSamples);
    assert_eq!(commands[1], Command::ExpectSamplesSince { min: 0, max: 2 });
    assert!(parse_script("mark-samples now").is_err());
    assert!(parse_script("expect-samples-since 1").is_err());
}

#[test]
fn expect_width_parses_and_rejects_bad_arguments() {
    let commands = parse_script("expect-width sidebar 280").unwrap();
    assert!(matches!(
        commands[0],
        Command::ExpectWidth { ref identifier, points } if identifier == "sidebar" && points == 280.0
    ));
    assert!(parse_script("expect-width sidebar").is_err());
    assert!(parse_script("expect-width sidebar wide").is_err());
}

#[test]
fn settings_commands_reject_bad_arguments() {
    assert!(parse_err("set-switch settings.compact maybe").line == 1);
    assert!(parse_script("set-segment settings.mode two").is_err());
    assert!(parse_script("expect-appearance sepia").is_err());
    assert!(parse_script("expect-frame settings.mode 1 2 3").is_err());
    assert!(parse_script("set-switch settings.compact").is_err());
}

#[test]
fn parses_scroll_and_expect_visible() {
    let commands = parse("scroll 5000\nscroll -800\nexpect-visible settings.activity\n");
    assert_eq!(
        commands,
        vec![
            Command::Scroll { delta: 5000.0 },
            Command::Scroll { delta: -800.0 },
            Command::ExpectVisible {
                identifier: "settings.activity".into(),
            },
        ]
    );
}

#[test]
fn scroll_and_expect_visible_reject_bad_arguments() {
    assert!(parse_script("scroll").is_err());
    assert!(parse_script("scroll down").is_err());
    assert!(parse_script("expect-visible").is_err());
    assert!(parse_script("expect-visible a b").is_err());
}

#[test]
fn parses_activate_with_and_without_title() {
    assert_eq!(
        parse("activate \"Flaude\""),
        vec![Command::Activate {
            title: Some("Flaude".into()),
        }]
    );
    assert_eq!(parse("activate"), vec![Command::Activate { title: None }],);
}

// --- the repository's own scripts (SPEC §11.4.5) ------------------------------------

/// Every `scripts/ui-tests/*.ui` file with its text, in name order.
fn repository_scripts() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/ui-tests");
    let mut scripts = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("scripts/ui-tests exists") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "ui") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            scripts.push((name, std::fs::read_to_string(&path).unwrap()));
        }
    }
    scripts.sort();
    scripts
}

/// Whether a script's last command ends the run: `quit`, or `signal` (the app dies by
/// the signal under test).
fn ends_the_run(commands: &[Command]) -> bool {
    matches!(
        commands.last(),
        Some(Command::Quit) | Some(Command::Signal { .. })
    )
}

/// The problem with one script, if any.
fn script_problem(name: &str, text: &str) -> Option<String> {
    match parse_script(text) {
        Err(error) => Some(format!("{name}: {error:?}")),
        Ok(commands) if !ends_the_run(&commands) => {
            Some(format!("{name}: does not end with `quit` or `signal`"))
        }
        Ok(_) => None,
    }
}

/// Scripts that need an unlocked screen only run when the owner is idle, so a typo or a
/// removed command in one would stay hidden for weeks: parse every script here, where
/// nothing is skipped.
#[test]
fn every_repository_script_parses_and_quits() {
    let problems: Vec<String> = repository_scripts()
        .iter()
        .filter_map(|(name, text)| script_problem(name, text))
        .collect();
    assert!(
        problems.is_empty(),
        "broken scripts:\n{}",
        problems.join("\n")
    );
}

/// A parser command no script uses is a handler nobody can see fail. Every command must
/// appear in at least one script, except the few listed here with their reason.
#[test]
fn every_driver_command_is_used_by_some_script() {
    // Known gaps, each with its reason; a new command must not join this list silently.
    let unused_on_purpose = [
        // Mouse drags need a real key window; no active-window drag script exists yet.
        "drag",
        // The trimmed Settings window has no stepper and does not scroll.
        "set-stepper",
        "scroll",
        // Superseded by `expect-key-window` in the scripts that exist.
        "expect-main-window",
        // Visibility is asserted through `expect-window` / `expect-header-title` instead.
        "expect-visible",
        // Hover is driven by `move` in the active-window scripts.
        "hover-row",
    ];
    let used: std::collections::HashSet<String> = repository_scripts()
        .iter()
        .flat_map(|(_, text)| text.lines().map(str::to_string).collect::<Vec<_>>())
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            line.split_whitespace().next().map(str::to_string)
        })
        .collect();
    let missing: Vec<&str> = COMMANDS
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !used.contains(*name) && !unused_on_purpose.contains(name))
        .collect();
    assert!(
        missing.is_empty(),
        "driver commands that no script uses (add a script or list the reason): {missing:?}"
    );
}
