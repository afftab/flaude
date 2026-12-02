//! Unit tests for the sidebar layout arithmetic.

use super::*;
use crate::tabs::SubAgentInfo;
use flaude_proto::AgentPhase::{Done, NeedsInput, Working};
use std::path::PathBuf;

fn tab_with(children: &[(Option<&str>, AgentPhase)]) -> Tab {
    let mut tab = Tab::new(TabId::new(), PathBuf::from("/tmp"));
    // A title that differs from the folder: the row has a second line (SPEC §3.4.1).
    tab.custom_title = Some("api".to_string());
    tab.agent.subagents = children
        .iter()
        .enumerate()
        .map(|(n, (kind, phase))| SubAgentInfo {
            id: format!("a{n}"),
            kind: kind.map(str::to_owned),
            phase: *phase,
            last_tool: None,
            awaiting: None,
            transcript: None,
        })
        .collect();
    tab
}

fn running(n: usize) -> Vec<(Option<&'static str>, AgentPhase)> {
    vec![(Some("Explore"), Working); n]
}

fn options(show_subagents: bool) -> Options {
    Options {
        layout: Layout {
            show_subagents,
            ..Layout::default()
        },
    }
}

fn tree(children: &[Tab]) -> SidebarLayout {
    layout(children, &options(true))
}

#[test]
fn axes_at_the_default_sidebar_width() {
    let width = theme::SIDEBAR_WIDTH;
    let root = axes(RowKind::Tab, width);
    assert_eq!(root.pill_x, 8.0);
    assert_eq!(root.glyph_x, 20.0);
    assert_eq!(root.text_x, 40.0);
    assert_eq!(root.status_center(), 204.0);
    for kind in [RowKind::Child, RowKind::More] {
        let nested = axes(kind, width);
        assert_eq!(nested.pill_x, 30.0, "{kind:?}");
        assert_eq!(nested.glyph_x, 38.0, "{kind:?}");
        assert_eq!(nested.text_x, 58.0, "{kind:?}");
        assert_eq!(nested.status_center(), 204.0, "{kind:?}");
    }
}

#[test]
fn axes_keep_their_relationships_at_other_widths() {
    for width in [theme::SIDEBAR_MIN_WIDTH, 200.0, theme::SIDEBAR_MAX_WIDTH] {
        let root = axes(RowKind::Tab, width);
        let nested = axes(RowKind::Child, width);
        // left axes are fixed by the spec, independent of the width
        assert_eq!(root.glyph_x, 20.0);
        assert_eq!(root.text_x, 40.0);
        assert_eq!(nested.pill_x, 30.0);
        assert_eq!(nested.glyph_x, nested.pill_x + 8.0);
        assert_eq!(nested.text_x, nested.glyph_x + 20.0);
        // the status axis is shared by every row and sits at the pill's text inset
        assert_eq!(nested.status_x, root.status_x);
        assert_eq!(nested.status_center(), width - 8.0 - 12.0 - 8.0);
        assert!(nested.text_x < nested.status_x);
    }
}

#[test]
fn row_heights_and_first_line_centres() {
    let tabs = [tab_with(&running(2))];
    let out = tree(&tabs);
    let kinds: Vec<RowKind> = out.rows.iter().map(|row| row.key.kind()).collect();
    assert_eq!(kinds, [RowKind::Tab, RowKind::Child, RowKind::Child]);
    assert_eq!(out.rows[0].height, 42.0);
    assert_eq!(out.rows[1].height, 42.0);
    assert_eq!(out.rows[2].y, 42.0 + 42.0);
    for row in &out.rows {
        assert_eq!(row.first_line - row.y, 13.0, "{:?}", row.key);
    }
    let last = out.rows.last().unwrap();
    assert_eq!(last.y + last.height, 42.0 + 42.0 + 42.0);
}

#[test]
fn compact_root_rows_centre_their_single_line() {
    let tabs = [tab_with(&running(1))];
    let out = layout(
        &tabs,
        &Options {
            layout: Layout {
                compact: true,
                ..Layout::default()
            },
        },
    );
    assert_eq!(out.rows[0].height, 32.0);
    assert_eq!(out.rows[0].first_line - out.rows[0].y, 15.0);
    assert_eq!(out.rows[1].height, 42.0);
    assert_eq!(out.rows[1].first_line - out.rows[1].y, 13.0);
    // the guide still starts 21 pt below the parent's top
    assert_eq!(out.guides[0].top, 21.0);
}

#[test]
fn row_counts_for_trees_with_zero_to_eight_children() {
    for n in 0..=8 {
        let tabs = [tab_with(&running(n))];
        let out = tree(&tabs);
        let (visible, hidden) = visible_children(&tabs[0]);
        let shown = if hidden > 0 { theme::OVERFLOW_ROWS } else { n };
        assert_eq!(out.rows.len(), 1 + shown + usize::from(hidden > 0), "{n}");
        assert_eq!(visible.len(), shown, "{n}");
        let guides = if n == 0 { 0 } else { 1 };
        assert_eq!(out.guides.len(), guides, "{n}");
    }
}

#[test]
fn guide_geometry_for_trees_with_one_to_eight_children() {
    for n in 1..=8 {
        let tabs = [tab_with(&running(n))];
        let out = tree(&tabs);
        let guide = &out.guides[0];
        assert_eq!(guide.x, 27.5, "{n}");
        assert_eq!(guide.top, 21.0, "{n}");
        assert_eq!(guide.elbows.len(), out.rows.len() - 1, "{n}");
        for (row, elbow) in out.rows[1..].iter().zip(&guide.elbows) {
            assert_eq!(elbow.y, row.first_line, "{n} children");
            assert_eq!(elbow.end_x, 30.0);
            assert_eq!(elbow.radius, 4.0);
        }
        let last_elbow = guide.elbows.last().unwrap().y;
        assert_eq!(last_elbow, out.rows.last().unwrap().first_line);
    }
}

#[test]
fn more_than_four_running_shows_three_rows_and_a_count() {
    let tabs = [tab_with(&running(6))];
    let (visible, hidden) = visible_children(&tabs[0]);
    assert_eq!(visible, [0, 1, 2]);
    assert_eq!(hidden, 3);
    let out = tree(&tabs);
    let keys: Vec<RowKey> = out.rows.iter().map(|row| row.key).collect();
    assert_eq!(keys[1], RowKey::Child(tabs[0].id, 0));
    assert_eq!(keys[3], RowKey::Child(tabs[0].id, 2));
    assert_eq!(keys[4], RowKey::More(tabs[0].id));
    assert_eq!(keys.len(), 5);
    // the guide continues past the first elbows to the `+3 more` row
    assert_eq!(out.guides[0].elbows.len(), 4);
    assert!(out.guides[0].elbows[0].y < out.guides[0].elbows[1].y);
    assert_eq!(
        out.guides[0].elbows.last().unwrap().y,
        out.rows[4].first_line
    );
}

#[test]
fn overflow_recovers_as_subagents_finish() {
    let mut children = running(6);
    let mut tabs = [tab_with(&children)];
    assert_eq!(visible_children(&tabs[0]).1, 3);
    // two finish: four still running, so every row shows and the count row goes away
    children[3].1 = Done;
    children[4].1 = Done;
    tabs[0] = tab_with(&children);
    let (visible, hidden) = visible_children(&tabs[0]);
    assert_eq!(hidden, 0);
    assert_eq!(visible, [0, 1, 2, 3, 4, 5]);
    // a finished child does not count towards the running total
    let mut mixed = running(6);
    mixed[0].1 = Done;
    tabs[0] = tab_with(&mixed);
    let (visible, hidden) = visible_children(&tabs[0]);
    assert_eq!(hidden, 2);
    assert_eq!(visible, [0, 1, 2, 3]);
    // once the finished ones are gone the list overflows again
    tabs[0] = tab_with(&running(5));
    let (visible, hidden) = visible_children(&tabs[0]);
    assert_eq!(visible, [0, 1, 2]);
    assert_eq!(hidden, 2);
}

#[test]
fn done_children_always_get_a_row() {
    let children = vec![(Some("Explore"), Done); 6];
    let tabs = [tab_with(&children)];
    let (visible, hidden) = visible_children(&tabs[0]);
    assert_eq!(hidden, 0);
    assert_eq!(visible.len(), 6);
    assert_eq!(tree(&tabs).rows.len(), 7);
}

#[test]
fn mixed_states_are_laid_out_the_same_way() {
    let children = vec![
        (Some("Explore"), Working),
        (None, NeedsInput),
        (Some("Plan"), Done),
        (Some("general-purpose"), Working),
        (Some("Explore"), Working),
    ];
    let tabs = [tab_with(&children)];
    let out = tree(&tabs);
    assert_eq!(out.rows.len(), 6);
    for row in &out.rows[1..] {
        let nested = axes(row.key.kind(), theme::SIDEBAR_WIDTH);
        assert_eq!(nested.text_x, 58.0);
        assert_eq!(nested.status_center(), 204.0);
    }
    assert_eq!(out.guides[0].elbows.len(), 5);
}

#[test]
fn hiding_subagents_leaves_only_tab_rows() {
    let tabs = [tab_with(&running(2)), tab_with(&running(1))];
    let out = layout(&tabs, &options(false));
    assert_eq!(
        out.rows.iter().map(|row| row.key).collect::<Vec<_>>(),
        [RowKey::Tab(tabs[0].id), RowKey::Tab(tabs[1].id)]
    );
    assert!(out.guides.is_empty());
}

#[test]
fn children_move_with_their_parent() {
    let first = tab_with(&running(2));
    let second = tab_with(&[]);
    let before = tree(&[first.clone(), second.clone()]);
    let after = tree(&[second.clone(), first.clone()]);
    let keys = |out: &SidebarLayout| out.rows.iter().map(|row| row.key).collect::<Vec<_>>();
    assert_eq!(
        keys(&after),
        [
            RowKey::Tab(second.id),
            RowKey::Tab(first.id),
            RowKey::Child(first.id, 0),
            RowKey::Child(first.id, 1)
        ]
    );
    let mut sorted_before = keys(&before);
    let mut sorted_after = keys(&after);
    sorted_before.sort_by_key(|key| format!("{key:?}"));
    sorted_after.sort_by_key(|key| format!("{key:?}"));
    assert_eq!(sorted_before, sorted_after);
    // the guide follows the group to its new position
    assert_eq!(after.guides[0].top, 42.0 + 21.0);
}

#[test]
fn nested_rows_belong_to_their_parent_for_clicks_and_hints() {
    let tab = tab_with(&running(2));
    let keys = row_keys(std::slice::from_ref(&tab), &options(true));
    assert_eq!(keys[0], RowKey::Tab(tab.id));
    // both nested rows select the parent tab; their kind tells them apart
    for key in &keys[1..] {
        assert_eq!(key.tab(), tab.id);
        assert_eq!(key.kind(), RowKind::Child);
    }
    assert_eq!(keys[0].kind(), RowKind::Tab);
    let more = RowKey::More(tab.id);
    assert_eq!(more.tab(), tab.id);
    assert_eq!(more.kind(), RowKind::More);
}

#[test]
fn nested_rows_are_not_drop_targets() {
    let tab = tab_with(&running(1));
    let keys = row_keys(std::slice::from_ref(&tab), &options(true));
    assert_eq!(
        drop_spot(keys.first().copied()),
        Some(DropSpot::Before(tab.id))
    );
    assert_eq!(drop_spot(Some(RowKey::Child(tab.id, 0))), None);
    assert_eq!(drop_spot(Some(RowKey::More(tab.id))), None);
    assert_eq!(drop_spot(None), None);
}

#[test]
fn only_tabs_with_nested_rows_get_a_guide() {
    let tabs = [tab_with(&[]), tab_with(&running(1)), tab_with(&[])];
    let out = tree(&tabs);
    assert_eq!(out.guides.len(), 1);
    assert_eq!(out.guides[0].tab, tabs[1].id);
    assert_eq!(out.guides[0].top, 42.0 + 21.0);
    assert_eq!(
        out.guides[0].elbows.last().unwrap().y,
        out.rows[2].first_line
    );
}

// --- pinned tabs and the divider (SPEC §3.17.2) --------------------------------------

fn pinned_tab(name: &str, pinned: bool) -> Tab {
    let mut tab = tab_with(&[]);
    tab.auto_title = name.to_string();
    tab.pinned = pinned;
    tab
}

#[test]
fn without_pins_there_is_no_divider() {
    let tabs = [pinned_tab("a", false), pinned_tab("b", false)];
    assert_eq!(tree(&tabs).divider, None);
}

#[test]
fn with_only_pins_there_is_no_divider() {
    let tabs = [pinned_tab("a", true), pinned_tab("b", true)];
    let out = tree(&tabs);
    assert_eq!(out.divider, None);
    assert_eq!(out.rows.len(), 2);
}

#[test]
fn the_divider_follows_the_last_pinned_tab() {
    let tabs = [
        pinned_tab("a", true),
        pinned_tab("b", true),
        pinned_tab("c", false),
    ];
    let out = tree(&tabs);
    // two 42 pt cells, then the hairline in the gap before the first unpinned row
    assert_eq!(out.divider, Some(84.0));
    assert_eq!(out.rows[2].y, 84.0);
    assert_eq!(out.rows.len(), 3);
}

#[test]
fn the_divider_is_in_the_gap_between_the_groups() {
    let tabs = [pinned_tab("a", true), pinned_tab("b", false)];
    let out = tree(&tabs);
    let divider = out.divider.expect("one divider");
    assert_eq!(divider, 42.0);
    assert_eq!(out.rows[0].y + out.rows[0].height, divider);
    assert_eq!(out.rows[1].y, divider);
}

#[test]
fn the_divider_ignores_children_and_subagent_rows() {
    // a pinned tab, then a root with a spawned tab and two sub-agents
    let mut tabs = vec![pinned_tab("p", true)];
    let mut root = tab_with(&running(2));
    root.auto_title = "root".to_string();
    let root_id = root.id;
    tabs.push(root);
    let mut spawned = tab_with(&[]);
    spawned.parent = Some(root_id);
    tabs.push(spawned);
    let out = tree(&tabs);
    assert_eq!(out.divider, Some(42.0), "right after the pinned group");
    assert_eq!(out.rows.len(), 5);
    assert_eq!(out.guides.len(), 1);
    // ... and stays put when the pinned group grows
    let mut more = vec![pinned_tab("p2", true)];
    more.extend(tabs);
    let out = tree(&more);
    assert_eq!(out.divider, Some(84.0));
}

#[test]
fn pinned_rows_keep_the_normal_anatomy_and_come_first() {
    let tabs = [pinned_tab("p", true), pinned_tab("a", false)];
    let out = tree(&tabs);
    let keys: Vec<RowKey> = out.rows.iter().map(|row| row.key).collect();
    assert_eq!(keys[0], RowKey::Tab(tabs[0].id));
    assert_eq!(out.rows[0].height, 42.0);
    assert_eq!(out.rows[0].first_line - out.rows[0].y, 13.0);
    for row in &out.rows {
        let axes = axes(row.key.kind(), theme::SIDEBAR_WIDTH);
        assert_eq!(axes.pill_x, 8.0);
        assert_eq!(axes.text_x, 40.0);
    }
}

// --- spawned tabs (SPEC §3.9.5) ------------------------------------------------------

/// A root with `spawned` tabs nested under it; the root's own sub-agents are `root_children`.
fn tree_with_spawned(spawned: usize, root_children: &[(Option<&str>, AgentPhase)]) -> Vec<Tab> {
    let root = tab_with(root_children);
    let root_id = root.id;
    let mut tabs = vec![root];
    for _ in 0..spawned {
        let mut child = tab_with(&[]);
        child.parent = Some(root_id);
        tabs.push(child);
    }
    tabs
}

fn keys_of(tabs: &[Tab]) -> Vec<RowKey> {
    row_keys(tabs, &options(true))
}

#[test]
fn spawned_tabs_flatten_between_the_root_and_its_subagents() {
    let tabs = tree_with_spawned(2, &[]);
    let out = tree(&tabs);
    assert_eq!(
        keys_of(&tabs),
        [
            RowKey::Tab(tabs[0].id),
            RowKey::Tab(tabs[1].id),
            RowKey::Tab(tabs[2].id)
        ]
    );
    assert_eq!(out.rows.len(), 3);
    assert_eq!(kind_of(&tabs[0], &Layout::default()), RowKind::Tab);
}

#[test]
fn spawned_tabs_are_40_point_rows_with_nested_axes() {
    let tabs = tree_with_spawned(2, &[]);
    let out = tree(&tabs);
    for row in &out.rows {
        assert_eq!(row.height, 42.0);
        assert_eq!(row.first_line - row.y, 13.0);
    }
    for tab in &tabs[1..] {
        let axes = axes(kind_of(tab, &Layout::default()), theme::SIDEBAR_WIDTH);
        assert_eq!(axes.pill_x, 30.0);
        assert_eq!(axes.glyph_x, 38.0);
        assert_eq!(axes.text_x, 58.0);
        assert_eq!(axes.status_center(), 204.0);
    }
}

#[test]
fn one_guide_reaches_every_spawned_tab_elbow() {
    let tabs = tree_with_spawned(2, &[]);
    let out = tree(&tabs);
    assert_eq!(out.guides.len(), 1);
    let guide = &out.guides[0];
    assert_eq!(guide.x, 27.5);
    assert_eq!(guide.top, 21.0);
    assert_eq!(guide.elbows.len(), 2);
    for (row, elbow) in out.rows[1..].iter().zip(&guide.elbows) {
        assert_eq!(elbow.y, row.first_line);
        assert_eq!(elbow.end_x, 30.0);
    }
}

#[test]
fn spawned_tabs_come_before_the_roots_subagent_rows() {
    let tabs = tree_with_spawned(2, &running(2));
    let out = tree(&tabs);
    let keys = keys_of(&tabs);
    assert_eq!(
        keys,
        [
            RowKey::Tab(tabs[0].id),
            RowKey::Tab(tabs[1].id),
            RowKey::Tab(tabs[2].id),
            RowKey::Child(tabs[0].id, 0),
            RowKey::Child(tabs[0].id, 1),
        ]
    );
    let heights: Vec<f64> = out.rows.iter().map(|row| row.height).collect();
    assert_eq!(heights, [42.0, 42.0, 42.0, 42.0, 42.0]);
    // one guide through both kinds, ending at the last sub-agent row
    assert_eq!(out.guides.len(), 1);
    assert_eq!(out.guides[0].elbows.len(), 4);
    assert_eq!(
        out.guides[0].elbows.last().unwrap().y,
        out.rows[4].first_line
    );
}

#[test]
fn a_spawned_tabs_own_subagents_follow_it() {
    let mut tabs = tree_with_spawned(1, &running(1));
    // the spawned tab runs a sub-agent of its own
    let mut spawned = tab_with(&running(1));
    spawned.parent = Some(tabs[0].id);
    tabs[1] = spawned;
    let keys = keys_of(&tabs);
    assert_eq!(
        keys,
        [
            RowKey::Tab(tabs[0].id),
            RowKey::Tab(tabs[1].id),
            RowKey::Child(tabs[1].id, 0),
            RowKey::Child(tabs[0].id, 0),
        ]
    );
    let out = tree(&tabs);
    assert_eq!(out.guides.len(), 1);
    assert_eq!(out.guides[0].elbows.len(), 3);
    assert_eq!(
        out.guides[0].elbows.last().unwrap().y,
        out.rows[3].first_line
    );
}

#[test]
fn overflow_after_spawned_tabs() {
    let tabs = tree_with_spawned(1, &running(6));
    let out = tree(&tabs);
    let keys = keys_of(&tabs);
    assert_eq!(
        keys,
        [
            RowKey::Tab(tabs[0].id),
            RowKey::Tab(tabs[1].id),
            RowKey::Child(tabs[0].id, 0),
            RowKey::Child(tabs[0].id, 1),
            RowKey::Child(tabs[0].id, 2),
            RowKey::More(tabs[0].id),
        ]
    );
    assert_eq!(out.guides[0].elbows.len(), 5);
    assert_eq!(
        out.guides[0].elbows.last().unwrap().y,
        out.rows[5].first_line
    );
}

#[test]
fn spawned_rows_are_42_points_even_in_compact_mode() {
    let tabs = tree_with_spawned(1, &[]);
    let out = layout(
        &tabs,
        &Options {
            layout: Layout {
                compact: true,
                ..Layout::default()
            },
        },
    );
    assert_eq!(out.rows[0].height, 32.0);
    assert_eq!(out.rows[1].height, 42.0);
    assert_eq!(out.rows[1].first_line - out.rows[1].y, 13.0);
}

/// A root row is one line unless its second line says something (SPEC §3.4.1): a plain
/// shell in the folder it is named after takes 32 pt (30 + gap), a differently named tab
/// or one with agent activity takes 42 pt.
#[test]
fn a_root_row_is_one_line_unless_it_has_something_to_say() {
    let mut plain = Tab::new(TabId::new(), PathBuf::from("/code/web"));
    plain.custom_title = Some("web".to_string());
    let mut renamed = Tab::new(TabId::new(), PathBuf::from("/code/web"));
    renamed.custom_title = Some("storefront".to_string());
    let mut busy = Tab::new(TabId::new(), PathBuf::from("/code/web"));
    busy.custom_title = Some("web".to_string());
    busy.agent.phase = Working;
    let out = layout(
        &[plain.clone(), renamed.clone(), busy.clone()],
        &options(true),
    );
    let heights: Vec<f64> = out.rows.iter().map(|row| row.height).collect();
    assert_eq!(heights, [32.0, 42.0, 42.0]);
    let kinds = [&plain, &renamed, &busy].map(|tab| kind_of(tab, &Layout::default()));
    assert_eq!(kinds, [RowKind::Line, RowKind::Tab, RowKind::Tab]);
    // the first line of a one-line row is centred in its 30 pt, a two-line row's is at 13
    assert_eq!(out.rows[0].first_line - out.rows[0].y, 15.0);
    assert_eq!(out.rows[1].first_line - out.rows[1].y, 13.0);
}
