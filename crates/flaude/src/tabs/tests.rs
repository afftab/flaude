//! Unit tests for the tab store and its change log.

use super::*;
use flaude_ctl::jobs::state::JobState;

fn tab(name: &str) -> Tab {
    Tab::new(TabId::new(), PathBuf::from(format!("/work/{name}")))
}

/// A store with `count` tabs, the last one active (like opening tabs one by one).
fn store_with(count: usize) -> (TabStore, Vec<TabId>) {
    let mut store = TabStore::new();
    let mut ids = Vec::new();
    for index in 0..count {
        let new_tab = tab(&format!("t{index}"));
        ids.push(new_tab.id);
        store.add(new_tab).unwrap();
        store.select(*ids.last().unwrap());
    }
    store.take_changes();
    (store, ids)
}

#[test]
fn fields_can_drop_the_title_for_an_editing_row() {
    let all = Fields::TITLE | Fields::STATUS | Fields::PIN | Fields::COLOR | Fields::CWD;
    assert_eq!(
        all.without(Fields::TITLE),
        Fields::STATUS | Fields::PIN | Fields::COLOR | Fields::CWD
    );
    assert_eq!(Fields::TITLE.without(Fields::TITLE), Fields(0));
    // a title-only change applies nothing to a cell being renamed
    assert!(!Fields::TITLE.without(Fields::TITLE).contains(Fields::TITLE));
}

/// Move Tab Up/Down is only enabled where `move_by` would change something (SPEC §6.5).
#[test]
fn can_move_by_predicts_exactly_where_move_by_changes_something() {
    let (mut store, ids) = store_with(3);
    // the top tab cannot move up, the bottom one cannot move down
    assert!(!store.can_move_by(ids[0], -1));
    assert!(store.can_move_by(ids[0], 1));
    assert!(store.can_move_by(ids[1], -1) && store.can_move_by(ids[1], 1));
    assert!(store.can_move_by(ids[2], -1));
    assert!(!store.can_move_by(ids[2], 1));
    // and the prediction agrees with what move_by actually does
    assert!(!store.move_by(ids[0], -1));
    assert!(store.move_by(ids[0], 1));
    // the tab moved down one slot: it can still move both ways
    assert!(store.can_move_by(ids[0], -1));
    assert!(store.can_move_by(ids[0], 1));
}

/// A spawned tab moves within its parent's children only (same clamping): the only
/// child can move neither way, its parent is the first of two roots.
#[test]
fn a_spawned_tab_moves_only_among_its_parents_children() {
    let (mut store, ids) = store_with(2);
    let child = tab("spawn");
    let child_id = child.id;
    store.add_with_parent(child, Some(ids[0])).unwrap();
    assert!(!store.can_move_by(child_id, -1));
    assert!(!store.can_move_by(child_id, 1));
    assert!(store.can_move_by(ids[0], 1), "two roots can swap");
}

/// The shared move rule at the edges.
#[test]
fn move_changes_order_clamps_at_the_group_edges() {
    assert!(!move_changes_order(0, 3, -1));
    assert!(!move_changes_order(2, 3, 1));
    assert!(move_changes_order(1, 3, -1));
    assert!(move_changes_order(1, 3, 1));
    // a single-element group cannot move at all
    assert!(!move_changes_order(0, 1, 1));
    assert!(!move_changes_order(0, 1, -1));
}

#[test]
fn add_and_select_track_mru_and_active() {
    let (store, ids) = store_with(3);
    assert_eq!(store.len(), 3);
    assert_eq!(store.active(), Some(ids[2]));
    assert_eq!(store.mru(), &[ids[2], ids[1], ids[0]]);
}

#[test]
fn add_emits_inserted_and_does_not_activate() {
    let mut store = TabStore::new();
    let new_tab = tab("a");
    let index = store.add(new_tab).unwrap();
    assert_eq!(index, 0);
    assert_eq!(store.take_changes(), vec![StoreChange::Inserted(0)]);
    assert_eq!(store.active(), None);
}

#[test]
fn select_emits_activated_once() {
    let (mut store, ids) = store_with(2);
    assert!(store.select(ids[0]));
    let changes = store.take_changes();
    assert!(changes.contains(&StoreChange::Activated {
        old: Some(ids[1]),
        new: Some(ids[0]),
    }));
    // selecting the already-active tab is silent
    store.select(ids[0]);
    assert!(store.take_changes().is_empty());
}

#[test]
fn default_title_is_cwd_basename() {
    assert_eq!(tab("api-server").title(), "api-server");
    assert_eq!(Tab::new(TabId::new(), PathBuf::from("/")).title(), "shell");
}

#[test]
fn close_active_suggests_mru_and_clears_active() {
    let (mut store, ids) = store_with(4);
    store.select(ids[0]);
    store.select(ids[2]); // mru: 2,0,3,1
    store.take_changes();
    assert_eq!(store.close(ids[2]), Some(ids[0]));
    assert_eq!(store.active(), None);
    let changes = store.take_changes();
    assert_eq!(changes[0], StoreChange::Removed(2));
    assert!(!store.mru().contains(&ids[2]));
}

#[test]
fn close_inactive_keeps_active_and_suggests_nothing() {
    let (mut store, ids) = store_with(3);
    assert_eq!(store.close(ids[0]), None);
    assert_eq!(store.active(), Some(ids[2]));
    assert_eq!(store.take_changes(), vec![StoreChange::Removed(0)]);
}

#[test]
fn close_last_tab_leaves_store_empty() {
    let (mut store, ids) = store_with(1);
    assert_eq!(store.close(ids[0]), None);
    assert!(store.is_empty());
    assert_eq!(store.active(), None);
}

#[test]
fn close_unknown_is_a_noop() {
    let (mut store, _) = store_with(2);
    assert_eq!(store.close(TabId::new()), None);
    assert_eq!(store.len(), 2);
    assert!(store.take_changes().is_empty());
}

#[test]
fn reorder_emits_moved_and_clamps() {
    let (mut store, ids) = store_with(4);
    assert!(store.move_by(ids[0], 2));
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Moved { from: 0, to: 2 }]
    );
    let order: Vec<_> = store.tabs().iter().map(|t| t.id).collect();
    assert_eq!(order, vec![ids[1], ids[2], ids[0], ids[3]]);
    assert!(!store.move_by(ids[3], 10));
    assert!(store.move_by(ids[3], -10));
    assert_eq!(store.tabs()[0].id, ids[3]);
    // moving to the position it already has is silent
    assert!(!store.move_by(ids[3], 0));
}

// --- nesting (SPEC §3.9.5) -----------------------------------------------------------

fn nested_store() -> (TabStore, Vec<TabId>) {
    // A(root) with children c1, c2, then B(root)
    let mut store = TabStore::new();
    let mut ids = Vec::new();
    let a = tab("a");
    let a_id = a.id;
    store.add(a).unwrap();
    for name in ["c1", "c2"] {
        let child = tab(name);
        ids.push(child.id);
        store.add_with_parent(child, Some(a_id)).unwrap();
    }
    let b = tab("b");
    let b_id = b.id;
    store.add(b).unwrap();
    store.take_changes();
    ids.insert(0, a_id);
    ids.push(b_id);
    (store, ids)
}

fn parent_of(store: &TabStore, id: TabId) -> Option<TabId> {
    store.get(id).and_then(|tab| tab.parent)
}

fn ids_in_order(store: &TabStore) -> Vec<TabId> {
    store.order()
}

#[test]
fn add_with_parent_nests_after_the_existing_children() {
    let (store, ids) = nested_store();
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[1], ids[2], ids[3]]);
    assert_eq!(parent_of(&store, ids[1]), Some(ids[0]));
    assert_eq!(parent_of(&store, ids[2]), Some(ids[0]));
    assert_eq!(parent_of(&store, ids[3]), None);
}

#[test]
fn add_with_parent_emits_inserted_at_the_nested_index() {
    let mut store = TabStore::new();
    let a = tab("a");
    let a_id = a.id;
    store.add(a).unwrap();
    store.take_changes();
    let child = tab("c");
    let index = store.add_with_parent(child, Some(a_id)).unwrap();
    assert_eq!(index, 1);
    assert_eq!(store.take_changes(), vec![StoreChange::Inserted(1)]);
    // and a second child goes after the first
    let child = tab("d");
    assert_eq!(store.add_with_parent(child, Some(a_id)).unwrap(), 2);
    assert_eq!(store.take_changes(), vec![StoreChange::Inserted(2)]);
}

#[test]
fn unknown_parent_creates_a_top_level_tab() {
    let mut store = TabStore::new();
    let orphan = tab("orphan");
    let id = orphan.id;
    let index = store.add_with_parent(orphan, Some(TabId::new())).unwrap();
    assert_eq!(index, 0);
    assert_eq!(parent_of(&store, id), None);
    assert_eq!(store.order(), vec![id]);
}

#[test]
fn a_nested_parent_resolves_to_its_top_level_ancestor() {
    let (mut store, ids) = nested_store();
    let grandchild = tab("g");
    let g_id = grandchild.id;
    let index = store.add_with_parent(grandchild, Some(ids[1])).unwrap();
    // after c2 (index 3), not after c1
    assert_eq!(index, 3);
    assert_eq!(parent_of(&store, g_id), Some(ids[0]));
    assert_eq!(
        ids_in_order(&store),
        vec![ids[0], ids[1], ids[2], g_id, ids[3]]
    );
    // the same resolution is visible before adding
    assert_eq!(store.resolve_parent(Some(ids[2])), Some(ids[0]));
    assert_eq!(store.resolve_parent(Some(ids[3])), Some(ids[3]));
    assert_eq!(store.resolve_parent(Some(TabId::new())), None);
    assert_eq!(store.resolve_parent(None), None);
}

#[test]
fn closing_a_parent_promotes_its_children_in_place() {
    let (mut store, ids) = nested_store();
    store.select(ids[1]);
    store.take_changes();
    assert_eq!(store.close(ids[0]), None, "the active child stays active");
    assert_eq!(store.active(), Some(ids[1]));
    assert_eq!(parent_of(&store, ids[1]), None);
    assert_eq!(parent_of(&store, ids[2]), None);
    assert_eq!(ids_in_order(&store), vec![ids[1], ids[2], ids[3]]);
    let changes = store.take_changes();
    assert_eq!(changes[0], StoreChange::Removed(0));
    assert!(changes.contains(&StoreChange::Updated(ids[1], Fields::PARENT)));
    assert!(changes.contains(&StoreChange::Updated(ids[2], Fields::PARENT)));
}

#[test]
fn closing_a_child_removes_only_it() {
    let (mut store, ids) = nested_store();
    store.select(ids[2]);
    store.take_changes();
    assert_eq!(
        store.close(ids[2]),
        Some(ids[0]),
        "the MRU neighbour is suggested"
    );
    assert_eq!(store.active(), None);
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[1], ids[3]]);
    assert_eq!(parent_of(&store, ids[1]), Some(ids[0]));
    assert_eq!(
        store.take_changes(),
        vec![
            StoreChange::Removed(2),
            StoreChange::Activated {
                old: Some(ids[2]),
                new: None,
            },
        ]
    );
}

#[test]
fn closing_the_last_tab_still_empties_the_store() {
    let mut store = TabStore::new();
    let a = tab("a");
    let a_id = a.id;
    store.add(a).unwrap();
    let child = tab("c");
    let c_id = child.id;
    store.add_with_parent(child, Some(a_id)).unwrap();
    store.take_changes();
    assert_eq!(store.close(c_id), None);
    assert_eq!(store.close(a_id), None);
    assert!(store.is_empty());
    assert_eq!(store.active(), None);
}

#[test]
fn closing_the_parent_of_the_active_tab_promotes_it() {
    let (mut store, ids) = nested_store();
    store.select(ids[2]);
    store.take_changes();
    assert_eq!(store.close(ids[0]), None);
    // the active child is still active and now top level
    assert_eq!(store.active(), Some(ids[2]));
    assert_eq!(parent_of(&store, ids[2]), None);
    assert_eq!(ids_in_order(&store), vec![ids[1], ids[2], ids[3]]);
}

#[test]
fn detach_promotes_right_after_the_former_parent() {
    // a with children c1, c2, c3, then b
    let mut store = TabStore::new();
    let a = tab("a");
    let a_id = a.id;
    store.add(a).unwrap();
    let mut children = Vec::new();
    for name in ["c1", "c2", "c3"] {
        let child = tab(name);
        children.push(child.id);
        store.add_with_parent(child, Some(a_id)).unwrap();
    }
    let b = tab("b");
    let b_id = b.id;
    store.add(b).unwrap();
    store.take_changes();
    // the last child detaches in place: it already follows the parent's group
    assert!(store.detach(children[2]));
    assert_eq!(parent_of(&store, children[2]), None);
    assert_eq!(
        ids_in_order(&store),
        vec![a_id, children[0], children[1], children[2], b_id]
    );
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(children[2], Fields::PARENT)]
    );
    // an earlier child moves to the end of the former parent's group
    assert!(store.detach(children[0]));
    assert_eq!(parent_of(&store, children[0]), None);
    assert_eq!(
        ids_in_order(&store),
        vec![a_id, children[1], children[0], children[2], b_id]
    );
    assert_eq!(
        store.take_changes(),
        vec![
            StoreChange::Moved { from: 1, to: 2 },
            StoreChange::Updated(children[0], Fields::PARENT),
        ]
    );
}

#[test]
fn detaching_a_top_level_or_unknown_tab_is_a_noop() {
    let (mut store, ids) = nested_store();
    assert!(!store.detach(ids[0]));
    assert!(!store.detach(ids[3]));
    assert!(!store.detach(TabId::new()));
    assert!(store.take_changes().is_empty());
}

#[test]
fn moving_a_spawned_tab_moves_it_among_its_siblings_only() {
    let (mut store, ids) = nested_store();
    assert!(store.move_by(ids[1], 1));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[2], ids[1], ids[3]]);
    assert_eq!(parent_of(&store, ids[1]), Some(ids[0]));
    // the last child cannot move past its siblings, even with a large offset
    assert!(!store.move_by(ids[1], 5));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[2], ids[1], ids[3]]);
    // and back up
    assert!(store.move_by(ids[1], -1));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[1], ids[2], ids[3]]);
}

#[test]
fn moving_a_root_moves_it_with_its_children() {
    let (mut store, ids) = nested_store();
    assert!(store.move_by(ids[0], 1));
    assert_eq!(ids_in_order(&store), vec![ids[3], ids[0], ids[1], ids[2]]);
    assert_eq!(parent_of(&store, ids[1]), Some(ids[0]));
    // a large move clamps to the end
    assert!(store.move_by(ids[3], 9));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[1], ids[2], ids[3]]);
}

#[test]
fn dropping_a_child_stays_among_its_siblings() {
    let (mut store, ids) = nested_store();
    // a child can be dropped before a sibling: c2 moves above c1
    assert!(store.can_drop(ids[2], DropSpot::Before(ids[1])));
    assert!(store.drop_at(ids[2], DropSpot::Before(ids[1])));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[2], ids[1], ids[3]]);
    // ... or just above the next root: the end of its parent's children
    assert!(store.can_drop(ids[2], DropSpot::Before(ids[3])));
    assert!(store.drop_at(ids[2], DropSpot::Before(ids[3])));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[1], ids[2], ids[3]]);
    // but never at top level, and never before its own parent
    assert!(!store.can_drop(ids[1], DropSpot::End));
    assert!(!store.can_drop(ids[1], DropSpot::Before(ids[0])));
    assert!(!store.drop_at(ids[1], DropSpot::End));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[1], ids[2], ids[3]]);
    assert!(!store.can_drop(TabId::new(), DropSpot::End));
}

#[test]
fn dropping_a_root_moves_its_whole_group() {
    let (mut store, ids) = nested_store();
    // a root moves before another root, with its children
    assert!(store.can_drop(ids[3], DropSpot::Before(ids[0])));
    assert!(store.drop_at(ids[3], DropSpot::Before(ids[0])));
    assert_eq!(ids_in_order(&store), vec![ids[3], ids[0], ids[1], ids[2]]);
    // a root cannot be dropped before a spawned tab, and End is allowed
    assert!(!store.can_drop(ids[0], DropSpot::Before(ids[1])));
    assert!(store.can_drop(ids[0], DropSpot::End));
    assert!(!store.can_drop(ids[0], DropSpot::Before(ids[0])));
}

#[test]
fn shortcuts_follow_the_flattened_order() {
    let (mut store, ids) = nested_store();
    // order: a, c1, c2, b
    assert_eq!(store.nth(1), Some(ids[0]));
    assert_eq!(store.nth(2), Some(ids[1]));
    assert_eq!(store.nth(3), Some(ids[2]));
    assert_eq!(store.nth(4), Some(ids[3]));
    assert_eq!(store.nth(5), None);
    assert_eq!(store.last(), Some(ids[3]));
    store.select(ids[1]);
    assert_eq!(store.neighbor(1), Some(ids[2]));
    assert_eq!(store.neighbor(-1), Some(ids[0]));
    assert_eq!(store.index_of(ids[2]), Some(2));
    assert_eq!(store.index_of(ids[3]), Some(3));
}

#[test]
fn group_range_covers_a_root_and_its_children() {
    let (store, ids) = nested_store();
    assert_eq!(store.group_range(ids[0]), Some(0..3));
    assert_eq!(store.group_range(ids[1]), Some(1..2));
    assert_eq!(store.group_range(ids[3]), Some(3..4));
    assert_eq!(store.group_range(TabId::new()), None);
}

fn agent(kind: AgentKind, title: Option<&str>, tool: Option<&str>) -> AgentInfo {
    AgentInfo {
        kind,
        phase: flaude_proto::AgentPhase::Working,
        session_title: title.map(str::to_owned),
        last_tool: tool.map(str::to_owned),
        awaiting: None,
        subagents: Vec::new(),
        background: Vec::new(),
        transcript: None,
    }
}

fn child(id: &str, kind: Option<&str>, phase: AgentPhase) -> SubAgentInfo {
    SubAgentInfo {
        id: id.into(),
        kind: kind.map(str::to_owned),
        phase,
        last_tool: None,
        awaiting: None,
        transcript: None,
    }
}

#[test]
fn agent_titles_follow_the_resolution_order() {
    let (mut store, ids) = store_with(1);
    let id = ids[0];
    store.set_agent(
        id,
        agent(AgentKind::Claude, Some("Refactor auth"), Some("Edit")),
    );
    assert_eq!(store.get(id).unwrap().title(), "Refactor auth");
    // a rename overrides the agent title (SPEC §3.8.1)
    store.rename(id, "mine");
    assert_eq!(store.get(id).unwrap().title(), "mine");
    // clearing the rename falls back to the session title
    store.rename(id, "");
    assert_eq!(store.get(id).unwrap().title(), "Refactor auth");
    // SessionEnd-like reset falls back to the terminal title
    store.set_agent(id, AgentInfo::default());
    assert_eq!(store.get(id).unwrap().title(), "t0");
}

#[test]
fn detected_agent_titles_are_cleaned_and_fall_back_to_the_directory() {
    let (mut store, ids) = store_with(1);
    let id = ids[0];
    store.set_auto_title(id, "⠂ Fix flaky tests");
    assert_eq!(
        store.get(id).unwrap().title(),
        "⠂ Fix flaky tests",
        "plain shell: as is"
    );
    // detection says Claude (no hook data): the glyph goes, the text stays
    store.set_agent(id, agent(AgentKind::Claude, None, None));
    assert_eq!(store.get(id).unwrap().title(), "Fix flaky tests");
    // a generic name is empty: the directory shows
    store.take_changes();
    store.set_auto_title(id, "✳ Claude Code");
    assert_eq!(store.get(id).unwrap().title(), "t0");
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::TITLE)]
    );
    // a status glyph alone is not a title change: nothing is emitted, the raw value moves
    store.set_auto_title(id, "⠂ Fix flaky tests");
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::TITLE)]
    );
    assert!(!store.set_auto_title(id, "⠙ Fix flaky tests"));
    assert!(store.take_changes().is_empty());
    assert_eq!(store.get(id).unwrap().auto_title, "⠙ Fix flaky tests");
}

#[test]
fn forgetting_the_terminal_title_shows_the_directory() {
    let (mut store, ids) = store_with(1);
    let id = ids[0];
    store.set_auto_title(id, "⠂ Fix flaky tests");
    store.take_changes();
    store.forget_terminal_title(id);
    assert_eq!(store.get(id).unwrap().title(), "t0");
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::TITLE)]
    );
    // nothing to forget: silent
    store.forget_terminal_title(id);
    assert!(store.take_changes().is_empty());
    store.forget_terminal_title(TabId::new());
}

#[test]
fn set_agent_drops_identical_values_and_marks_title_changes() {
    let (mut store, ids) = store_with(1);
    let id = ids[0];
    assert!(store.set_agent(id, agent(AgentKind::Claude, Some("s"), None)));
    store.take_changes();
    assert!(!store.set_agent(id, agent(AgentKind::Claude, Some("s"), None)));
    // a new tool is an agent-only change (the title is untouched)
    assert!(store.set_agent(id, agent(AgentKind::Claude, Some("s"), Some("Edit"))));
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::AGENT)]
    );
    // a new session title also changes the resolved title
    assert!(store.set_agent(id, agent(AgentKind::Claude, Some("s2"), Some("Edit"))));
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::AGENT | Fields::TITLE)]
    );
    // unknown tab ids are ignored
    assert!(!store.set_agent(TabId::new(), agent(AgentKind::Codex, None, None)));
}

#[test]
fn set_agent_flags_child_changes() {
    let (mut store, ids) = store_with(1);
    let id = ids[0];
    let mut info = agent(AgentKind::Claude, Some("s"), Some("Task"));
    assert!(store.set_agent(id, info.clone()));
    store.take_changes();
    // a sub-agent appearing is a child change (rows are inserted) and an agent change
    info.subagents
        .push(child("a1", Some("Explore"), AgentPhase::Working));
    assert!(store.set_agent(id, info.clone()));
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::AGENT | Fields::CHILDREN)]
    );
    // the same list again: dropped
    assert!(!store.set_agent(id, info.clone()));
    // a child's phase moving is an agent-only change (no structural row change)
    info.subagents[0].phase = AgentPhase::Done;
    assert!(store.set_agent(id, info.clone()));
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::AGENT)]
    );
    // the last child leaving is a child change
    info.subagents.clear();
    assert!(store.set_agent(id, info));
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(id, Fields::AGENT | Fields::CHILDREN)]
    );
}

#[test]
fn rename_custom_wins_and_empty_clears() {
    let (mut store, ids) = store_with(1);
    store.set_auto_title(ids[0], "zsh");
    assert_eq!(store.get(ids[0]).unwrap().title(), "zsh");
    store.rename(ids[0], "  my tab ");
    assert_eq!(store.get(ids[0]).unwrap().title(), "my tab");
    store.set_auto_title(ids[0], "vim");
    assert_eq!(store.get(ids[0]).unwrap().title(), "my tab");
    store.rename(ids[0], "");
    assert_eq!(store.get(ids[0]).unwrap().title(), "vim");
}

#[test]
fn the_job_state_is_recorded_with_a_status_change_and_reports_what_it_replaced() {
    let (mut store, ids) = store_with(1);
    // the first probe reports "nothing was there before" but still emits the change
    let previous = store.set_job_state(ids[0], JobState::Running);
    assert_eq!(previous, None);
    assert_eq!(
        store.get(ids[0]).unwrap().job_state,
        Some(JobState::Running)
    );
    // the transition hands the caller the state it replaced (the notification decides on it)
    let previous = store.set_job_state(ids[0], JobState::Done(0));
    assert_eq!(previous, Some(JobState::Running));
    // an unchanged state emits nothing
    assert_eq!(store.set_job_state(ids[0], JobState::Done(0)), None);
    let changes = store.take_changes();
    assert_eq!(
        changes,
        vec![
            StoreChange::Updated(ids[0], Fields::STATUS),
            StoreChange::Updated(ids[0], Fields::STATUS),
        ]
    );
}

#[test]
fn a_job_state_on_an_unknown_tab_is_dropped() {
    let mut store = TabStore::new();
    assert_eq!(store.set_job_state(TabId::new(), JobState::Lost), None);
}

#[test]
fn identical_values_are_dropped_before_emitting() {
    let (mut store, ids) = store_with(1);
    assert!(store.set_auto_title(ids[0], "claude"));
    assert!(!store.set_auto_title(ids[0], "claude"));
    assert!(store.set_cwd(ids[0], PathBuf::from("/a")));
    assert!(!store.set_cwd(ids[0], PathBuf::from("/a")));
    store.set_status(ids[0], TabStatus::Idle);
    store.rename(ids[0], "");
    let changes = store.take_changes();
    assert_eq!(
        changes,
        vec![
            StoreChange::Updated(ids[0], Fields::TITLE),
            StoreChange::Updated(ids[0], Fields::CWD),
        ]
    );
}

#[test]
fn neighbors_wrap_and_nth() {
    let (mut store, ids) = store_with(3);
    store.select(ids[0]);
    assert_eq!(store.neighbor(-1), Some(ids[2]));
    assert_eq!(store.neighbor(1), Some(ids[1]));
    assert_eq!(store.nth(1), Some(ids[0]));
    assert_eq!(store.nth(0), None);
    assert_eq!(store.nth(4), None);
    assert_eq!(store.last(), Some(ids[2]));
}

#[test]
fn bell_marks_unread_only_when_inactive_and_clears_on_select() {
    let (mut store, ids) = store_with(2);
    store.set_status(ids[1], TabStatus::Bell); // active tab
    assert!(!store.get(ids[1]).unwrap().unread);
    store.set_status(ids[0], TabStatus::Bell);
    assert!(store.get(ids[0]).unwrap().unread);
    store.select(ids[0]);
    let selected = store.get(ids[0]).unwrap();
    assert!(!selected.unread);
    assert_eq!(selected.status, TabStatus::Idle);
}

// --- pinning and colours (SPEC §3.16, §3.17) ---------------------------------------

fn nested_with_child() -> (TabStore, TabId, TabId) {
    let mut store = TabStore::new();
    let root = tab("root");
    let root_id = root.id;
    store.add(root).unwrap();
    let child = tab("child");
    let child_id = child.id;
    store.add_with_parent(child, Some(root_id)).unwrap();
    store.take_changes();
    (store, root_id, child_id)
}

#[test]
fn pin_stores_the_cwd_promotes_children_and_moves_to_the_group() {
    let (mut store, root_id, child_id) = nested_with_child();
    store.add(tab("other")).unwrap();
    let other_id = store.tabs()[2].id;
    store.take_changes();
    assert!(store.pin(root_id));
    let tab = store.get(root_id).unwrap();
    assert!(tab.pinned);
    assert_eq!(tab.pin_cwd.as_deref(), Some(Path::new("/work/root")));
    assert_eq!(tab.parent, None);
    assert_eq!(parent_of(&store, child_id), None, "the child is promoted");
    assert_eq!(store.tabs()[0].id, root_id, "pinned first");
    assert_eq!(store.tabs()[2].id, other_id);
    // the tab already sat at the top of the list, so no row moved
    let changes = store.take_changes();
    assert!(changes.contains(&StoreChange::Updated(root_id, Fields::PIN)));
    assert!(changes.contains(&StoreChange::Updated(child_id, Fields::PARENT)));
    assert_no_row_moves(&changes);
    // pinning again is a no-op
    assert!(!store.pin(root_id));
    assert!(store.take_changes().is_empty());
}

/// Asserts the change set carries no `Moved` row events.
fn assert_no_row_moves(changes: &[StoreChange]) {
    let moves = changes
        .iter()
        .filter(|change| matches!(change, StoreChange::Moved { .. }))
        .count();
    assert_eq!(moves, 0, "no row moved: {changes:?}");
}

#[test]
fn pinning_again_moves_the_bookmark_to_the_current_directory() {
    let mut store = TabStore::new();
    let root = tab("root");
    let root_id = root.id;
    store.add(root).unwrap();
    store.pin(root_id);
    assert!(store.set_cwd(root_id, PathBuf::from("/work/elsewhere")));
    store.take_changes();
    assert!(store.pin(root_id), "the bookmark follows the new directory");
    assert_eq!(
        store.get(root_id).unwrap().pin_cwd.as_deref(),
        Some(Path::new("/work/elsewhere"))
    );
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(root_id, Fields::PIN)]
    );
    assert_eq!(store.tabs()[0].id, root_id, "the row did not move");
    // the bookmark now matches, so a further pin changes nothing
    assert!(!store.pin(root_id));
    assert!(store.take_changes().is_empty());
}

#[test]
fn pinning_a_spawned_tab_detaches_it_from_its_parent() {
    let (mut store, root_id, child_id) = nested_with_child();
    store.take_changes();
    assert!(store.pin(child_id));
    let tab = store.get(child_id).unwrap();
    assert!(tab.pinned);
    assert_eq!(tab.parent, None);
    // the pinned child sits at the top, above its former parent
    let order = ids_in_order(&store);
    assert_eq!(order, [child_id, root_id]);
    let changes = store.take_changes();
    assert!(changes.contains(&StoreChange::Updated(child_id, Fields::PARENT)));
    assert!(changes.contains(&StoreChange::Updated(child_id, Fields::PIN)));
}

#[test]
fn a_pinned_tab_never_gets_children() {
    let mut store = TabStore::new();
    let root = tab("root");
    let root_id = root.id;
    store.add(root).unwrap();
    assert!(store.pin(root_id));
    assert_eq!(store.resolve_parent(Some(root_id)), None);
    let child = tab("child");
    let child_id = child.id;
    let index = store.add_with_parent(child, Some(root_id)).unwrap();
    assert_eq!(index, 1, "appended after the pinned group");
    assert_eq!(parent_of(&store, child_id), None);
    // ... and the new tab does not inherit the pinned tab's hue as a child would
    assert_eq!(store.get(child_id).unwrap().color.slot, 1);
}

#[test]
fn unpin_clears_the_bookmark_and_moves_to_the_end_of_the_rest() {
    let mut store = TabStore::new();
    let first = tab("first");
    let first_id = first.id;
    store.add(first).unwrap();
    store.pin(first_id);
    let second = tab("second");
    let second_id = second.id;
    store.add(second).unwrap();
    store.take_changes();
    assert!(store.unpin(first_id));
    let tab = store.get(first_id).unwrap();
    assert!(!tab.pinned);
    assert_eq!(tab.pin_cwd, None);
    assert_eq!(
        ids_in_order(&store),
        [second_id, first_id],
        "below the rest"
    );
    let changes = store.take_changes();
    assert_eq!(
        changes,
        vec![
            StoreChange::Moved { from: 0, to: 1 },
            StoreChange::Updated(first_id, Fields::PIN),
        ]
    );
    assert!(!store.unpin(first_id));
    assert!(!store.unpin(TabId::new()));
}

#[test]
fn moves_stay_on_their_side_of_the_divider() {
    let mut store = divider_store();
    let (pinned_id, one_id, two_id) = divider_ids(&store);
    store.take_changes();
    // a pinned tab cannot move down into the rest, however large the offset
    assert!(!store.move_by(pinned_id, 1));
    assert!(!store.move_by(pinned_id, 9));
    // an unpinned tab cannot move up into the pinned group
    assert!(!store.move_by(one_id, -1));
    // inside the rest the move still works
    assert!(store.move_by(two_id, -1));
    assert_eq!(ids_in_order(&store), [pinned_id, two_id, one_id]);
}

#[test]
fn drops_never_cross_the_divider() {
    let mut store = divider_store();
    let (pinned_id, one_id, _two_id) = divider_ids(&store);
    // a pinned tab cannot be dropped at the end (that is the rest) ...
    assert!(!store.can_drop(pinned_id, DropSpot::End));
    // ... nor before a later unpinned one, and the other way round
    assert!(!store.can_drop(pinned_id, DropSpot::Before(_two_id)));
    assert!(!store.can_drop(one_id, DropSpot::Before(pinned_id)));
    assert!(!store.drop_at(one_id, DropSpot::Before(pinned_id)));
    // but a pinned tab may be dropped before another pinned tab
    let other = tab("other");
    let other_id = other.id;
    store.add(other).unwrap();
    store.pin(other_id);
    assert!(store.can_drop(other_id, DropSpot::Before(pinned_id)));
    assert!(store.drop_at(other_id, DropSpot::Before(pinned_id)));
    assert_eq!(store.tabs()[0].id, other_id);
    // pin/unpin is the only way across
    assert!(store.unpin(other_id));
    assert_eq!(store.tabs()[0].id, pinned_id);
}

#[test]
fn a_pinned_tab_can_be_dropped_below_the_last_pinned_one() {
    let mut store = TabStore::new();
    let mut pinned = Vec::new();
    for name in ["p1", "p2", "p3"] {
        let new_tab = tab(name);
        pinned.push(new_tab.id);
        store.add(new_tab).unwrap();
        store.pin(pinned[pinned.len() - 1]);
    }
    let one = tab("one");
    let one_id = one.id;
    store.add(one).unwrap();
    store.take_changes();
    // the gap above the first unpinned tab is the end of the pinned group
    let spot = DropSpot::Before(one_id);
    assert!(store.can_drop(pinned[0], spot));
    assert!(store.drop_at(pinned[0], spot));
    assert_eq!(
        ids_in_order(&store),
        [pinned[1], pinned[2], pinned[0], one_id]
    );
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Moved { from: 0, to: 2 }]
    );
    // already last: the same drop changes nothing and reports nothing
    assert!(store.can_drop(pinned[0], spot));
    assert!(!store.drop_at(pinned[0], spot));
    assert!(store.take_changes().is_empty());
}

#[test]
fn a_spawned_tab_can_be_dropped_below_the_last_group() {
    // a with children c1, c2 and no following root
    let mut store = TabStore::new();
    let a = tab("a");
    let a_id = a.id;
    store.add(a).unwrap();
    let mut children = Vec::new();
    for name in ["c1", "c2"] {
        let child = tab(name);
        children.push(child.id);
        store.add_with_parent(child, Some(a_id)).unwrap();
    }
    store.take_changes();
    let spot = DropSpot::End;
    assert!(store.can_drop(children[0], spot));
    assert!(store.drop_at(children[0], spot));
    assert_eq!(ids_in_order(&store), [a_id, children[1], children[0]]);
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Moved { from: 1, to: 2 }]
    );
    // the last child dropped at the end again: nothing moves
    assert!(store.can_drop(children[0], spot));
    assert!(!store.drop_at(children[0], spot));
    assert!(store.take_changes().is_empty());
    // with a root following the group the end of the table is another group
    store.add(tab("b")).unwrap();
    assert!(!store.can_drop(children[0], spot));
}

#[test]
fn dropping_a_child_before_its_next_sibling_changes_nothing() {
    let (mut store, ids) = nested_store();
    // c1 is already right before c2: no move and no event
    let spot = DropSpot::Before(ids[2]);
    assert!(store.can_drop(ids[1], spot));
    assert!(!store.drop_at(ids[1], spot));
    assert_eq!(ids_in_order(&store), vec![ids[0], ids[1], ids[2], ids[3]]);
    assert!(store.take_changes().is_empty());
    // c2 before c1 is a real move, reported once
    assert!(store.drop_at(ids[2], DropSpot::Before(ids[1])));
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Moved { from: 2, to: 1 }]
    );
}

#[test]
fn adding_a_tab_whose_id_is_live_is_refused() {
    let mut store = TabStore::new();
    let first = tab("first");
    let id = first.id;
    assert_eq!(store.add(first), Some(0));
    store.take_changes();
    // the same id again, top level or nested: nothing is added
    let mut again = tab("again");
    again.id = id;
    assert_eq!(store.add(again), None);
    let mut nested = tab("nested");
    nested.id = id;
    assert_eq!(store.add_with_parent(nested, None), None);
    assert_eq!(store.len(), 1);
    assert_eq!(store.get(id).unwrap().cwd, PathBuf::from("/work/first"));
    assert!(store.take_changes().is_empty());
}

/// One pinned tab above two plain tabs.
fn divider_store() -> TabStore {
    let mut store = TabStore::new();
    let pinned = tab("pinned");
    let pinned_id = pinned.id;
    store.add(pinned).unwrap();
    store.pin(pinned_id);
    store.add(tab("one")).unwrap();
    store.add(tab("two")).unwrap();
    store
}

/// The ids of `divider_store`, in creation order.
fn divider_ids(store: &TabStore) -> (TabId, TabId, TabId) {
    let ids: Vec<TabId> = store.tabs().iter().map(|tab| tab.id).collect();
    (ids[0], ids[1], ids[2])
}

#[test]
fn five_new_tabs_get_five_hues() {
    let mut store = TabStore::new();
    let mut slots = Vec::new();
    for index in 0..5 {
        let new_tab = tab(&format!("t{index}"));
        let id = new_tab.id;
        store.add(new_tab).unwrap();
        slots.push(store.get(id).unwrap().color.slot);
    }
    assert_eq!(slots, [0, 1, 2, 3, 4]);
    assert_eq!(
        store
            .tabs()
            .iter()
            .map(|tab| tab.color.slot)
            .collect::<Vec<_>>(),
        slots
    );
}

#[test]
fn closing_frees_the_slot_and_a_spawned_tab_inherits_its_parent_hue() {
    let mut store = TabStore::new();
    let mut ids = Vec::new();
    for index in 0..HUE_COUNT {
        let new_tab = tab(&format!("t{index}"));
        ids.push(new_tab.id);
        store.add(new_tab).unwrap();
    }
    // every slot is taken: the ninth tab round-robins back to the first
    let extra = tab("extra");
    let extra_id = extra.id;
    store.add(extra).unwrap();
    assert_eq!(store.get(extra_id).unwrap().color.slot, 0);
    // closing one tab frees its slot for the next one
    store.close(ids[3]);
    let reopened = tab("reopened");
    let reopened_id = reopened.id;
    store.add(reopened).unwrap();
    assert_eq!(store.get(reopened_id).unwrap().color.slot, 3);
    // a spawned tab takes its parent's hue
    let spawned = tab("spawned");
    let spawned_id = spawned.id;
    store.add_with_parent(spawned, Some(ids[5])).unwrap();
    assert_eq!(store.get(spawned_id).unwrap().color.slot, 5);
    assert_eq!(store.get(ids[5]).unwrap().color.slot, 5);
}

#[test]
fn an_explicit_color_overrides_and_automatic_returns_to_a_free_slot() {
    let mut store = TabStore::new();
    let a = tab("a");
    let a_id = a.id;
    store.add(a).unwrap();
    store.add(tab("b")).unwrap();
    store.take_changes();
    assert!(store.set_color(a_id, Some(6)));
    let tab = store.get(a_id).unwrap();
    assert_eq!(tab.color.explicit, Some(6));
    assert_eq!(tab.color.slot, 6);
    assert_eq!(
        store.take_changes(),
        vec![StoreChange::Updated(a_id, Fields::COLOR)]
    );
    // the same choice again is silent
    assert!(!store.set_color(a_id, Some(6)));
    assert!(store.take_changes().is_empty());
    // Automatic: the first slot nobody else uses (0 is free again)
    assert!(store.set_color(a_id, None));
    assert_eq!(store.get(a_id).unwrap().color.slot, 0);
    assert_eq!(store.get(a_id).unwrap().color.explicit, None);
    // an unknown tab is ignored
    assert!(!store.set_color(TabId::new(), Some(1)));
}

#[test]
fn assign_hue_round_robins_once_every_slot_is_used() {
    assert_eq!(assign_hue(&[], None), 0);
    assert_eq!(assign_hue(&[0, 1], None), 2);
    assert_eq!(assign_hue(&[1, 0, 3, 2, 4, 5, 7, 6], None), 0);
    assert_eq!(
        assign_hue(&[0, 0, 0], None),
        1,
        "duplicates do not block a slot"
    );
    assert_eq!(assign_hue(&[], Some(5)), 5, "a spawned tab inherits");
    assert_eq!(assign_hue(&[5], Some(5)), 5);
}

#[test]
fn observers_see_changes_after_mutation() {
    use std::cell::Cell;
    let store = SharedStore::new();
    let count = Rc::new(Cell::new(0));
    let seen = count.clone();
    let reader = store.clone();
    store.subscribe(move |_| {
        // reading inside an observer must not panic
        reader.read(|s| assert!(s.len() <= 1));
        seen.set(seen.get() + 1);
    });
    let new_tab = tab("a");
    store.update(|s| s.add(new_tab).unwrap());
    assert_eq!(count.get(), 1);
}

// --- property: every event sequence explains the row diff (SPEC §7.1.3a) -------------

/// Deterministic xorshift64* PRNG; tests stay seed-stable without external crates.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// The row model: parents and sidebar order, changed ONLY by the store's events.
/// Replaying the events must always land on the rows the store shows.
#[derive(Default)]
struct Model {
    parents: std::collections::HashMap<TabId, Option<TabId>>,
    order: Vec<TabId>,
}

impl Model {
    /// Rows spanned by the group starting at `from` (a root plus its children).
    fn group_len(&self, from: usize) -> usize {
        let root = self.order[from];
        let mut end = from + 1;
        while self
            .order
            .get(end)
            .is_some_and(|id| self.parents.get(id) == Some(&Some(root)))
        {
            end += 1;
        }
        end - from
    }

    /// Replay the events of one mutation; `inserted` carries the id of a create.
    fn apply(&mut self, events: &[StoreChange], inserted: Option<TabId>) {
        for event in events {
            self.apply_one(event, inserted);
        }
    }

    /// One event's effect on the row model.
    fn apply_one(&mut self, event: &StoreChange, inserted: Option<TabId>) {
        match *event {
            StoreChange::Inserted(index) => {
                let id = inserted.expect("only creates emit Inserted");
                self.order.insert(index, id);
            }
            StoreChange::Removed(index) => {
                let id = self.order.remove(index);
                self.parents.remove(&id);
            }
            StoreChange::Moved { from, to } => {
                let len = self.group_len(from);
                let group: Vec<TabId> = self.order.drain(from..from + len).collect();
                self.order.splice(to..to, group);
            }
            StoreChange::Updated(_, _) | StoreChange::Activated { .. } => {}
        }
    }

    fn set_parent(&mut self, id: TabId, parent: Option<TabId>) {
        self.parents.insert(id, parent);
    }

    fn children_of(&self, id: TabId) -> Vec<TabId> {
        self.order
            .iter()
            .filter(|child| self.parents.get(child) == Some(&Some(id)))
            .copied()
            .collect()
    }

    fn live(&self) -> Vec<TabId> {
        self.order.clone()
    }
}

/// Structural invariants that must hold after every mutation (SPEC §7.1).
fn assert_consistent(store: &TabStore, model: &Model) {
    let ids: Vec<TabId> = store.tabs().iter().map(|tab| tab.id).collect();
    assert_eq!(store.order(), ids, "backing list stays in sidebar order");
    assert_eq!(model.order, ids, "the events explain every row change");
    for tab in store.tabs() {
        if let Some(parent) = tab.parent {
            let parent_tab = store.get(parent).expect("parent is live");
            assert!(parent_tab.parent.is_none(), "parents are top level");
        }
    }
    if let Some(id) = store.active() {
        assert!(store.get(id).is_some(), "the active tab is live");
    }
    let mut mru = store.mru().to_vec();
    mru.sort_by_key(|id| id.0);
    let mut live = model.live();
    live.sort_by_key(|id| id.0);
    assert_eq!(mru, live, "mru is exactly the live tabs");
    assert_pinned_prefix(store);
}

/// Pinned tabs are a prefix, are top level and never own children (SPEC §3.17.2).
fn assert_pinned_prefix(store: &TabStore) {
    let mut seen_unpinned = false;
    for tab in store.tabs() {
        assert!(tab.color.slot < HUE_COUNT, "slot inside the palette");
        if !tab.pinned {
            seen_unpinned = true;
            assert!(tab.pin_cwd.is_none(), "only a pinned tab keeps a directory");
            continue;
        }
        assert!(!seen_unpinned, "pinned tabs come first");
        assert_eq!(tab.parent, None, "a pinned tab is top level");
        assert!(tab.pin_cwd.is_some(), "a pinned tab knows its directory");
    }
}

/// One random mutation, applied to the store and replayed on the model.
fn random_op(store: &mut TabStore, model: &mut Model, rng: &mut Rng) {
    let live = model.live();
    match rng.below(12) {
        0 | 1 => op_create(store, model, rng, &live),
        2 => op_close(store, model, rng, &live),
        3 | 4 => op_move(store, model, rng, &live),
        5 => op_drop(store, model, rng, &live),
        6 => op_detach(store, model, rng, &live),
        7 => op_select(store, model, rng, &live),
        8 => op_status(store, model, rng, &live),
        9 => op_pin(store, model, rng, &live),
        10 => op_color(store, rng, &live),
        _ => op_rename(store, model, rng, &live),
    }
}

fn op_create(store: &mut TabStore, model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    let parent = match live.is_empty() || rng.below(3) == 0 {
        true => None,
        false => Some(*rng.pick(live)),
    };
    let new_tab = tab("p");
    let id = new_tab.id;
    let index = store.add_with_parent(new_tab, parent).unwrap();
    // The store resolves the parent (a pinned parent means top level, SPEC §3.17.2).
    let resolved = store.get(id).and_then(|tab| tab.parent);
    let events = store.take_changes();
    model.apply(&events, Some(id));
    model.set_parent(id, resolved);
    assert_eq!(events, vec![StoreChange::Inserted(index)]);
    assert_eq!(model.order.get(index), Some(&id));
}

fn op_close(store: &mut TabStore, model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    if live.is_empty() {
        return;
    }
    let id = *rng.pick(live);
    let promoted = model.children_of(id);
    store.close(id);
    let events = store.take_changes();
    model.apply(&events, None);
    for child in promoted {
        model.set_parent(child, None);
    }
}

fn op_move(store: &mut TabStore, model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    if live.is_empty() {
        return;
    }
    let id = *rng.pick(live);
    let offset = *rng.pick(&[-2_isize, -1, 1, 2]);
    store.move_by(id, offset);
    let events = store.take_changes();
    model.apply(&events, None);
    assert!(events.len() <= 1, "a move emits at most one event");
}

fn op_drop(store: &mut TabStore, model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    if live.len() < 2 {
        return;
    }
    let dragged = *rng.pick(live);
    let spot = match rng.below(2) {
        0 => DropSpot::End,
        _ => DropSpot::Before(*rng.pick(live)),
    };
    store.drop_at(dragged, spot);
    let events = store.take_changes();
    model.apply(&events, None);
}

/// Pin or unpin one tab. Its children are promoted first, exactly like a close, so the
/// model's parents are up to date when the `Moved` event is replayed.
fn op_pin(store: &mut TabStore, model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    if live.is_empty() {
        return;
    }
    let id = *rng.pick(live);
    let promoted = model.children_of(id);
    let pinned = store.get(id).is_some_and(|tab| tab.pinned);
    for child in promoted {
        model.set_parent(child, None);
    }
    if pinned {
        store.unpin(id);
    } else {
        store.pin(id);
    }
    // Pinning detaches a spawned tab from its parent (SPEC §3.17.2).
    let parent = store.get(id).and_then(|tab| tab.parent);
    model.set_parent(id, parent);
    let events = store.take_changes();
    model.apply(&events, None);
}

/// Pick a colour, or go back to Automatic.
fn op_color(store: &mut TabStore, rng: &mut Rng, live: &[TabId]) {
    if live.is_empty() {
        return;
    }
    let id = *rng.pick(live);
    let slot = rng.below(HUE_COUNT as usize + 1);
    let explicit = if slot == HUE_COUNT as usize {
        None
    } else {
        Some(slot as u8)
    };
    store.set_color(id, explicit);
    store.take_changes();
}

fn op_detach(store: &mut TabStore, model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    let nested: Vec<TabId> = live
        .iter()
        .filter(|id| model.parents.get(id).is_some_and(|p| p.is_some()))
        .copied()
        .collect();
    if nested.is_empty() {
        return;
    }
    let id = *rng.pick(&nested);
    assert!(store.detach(id));
    let events = store.take_changes();
    model.set_parent(id, None);
    model.apply(&events, None);
}

fn op_select(store: &mut TabStore, _model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    if live.is_empty() {
        return;
    }
    let id = *rng.pick(live);
    store.select(id);
    store.take_changes();
    assert_eq!(store.active(), Some(id));
}

fn op_status(store: &mut TabStore, _model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    if live.is_empty() {
        return;
    }
    let id = *rng.pick(live);
    let status = *rng.pick(&[TabStatus::Idle, TabStatus::Bell, TabStatus::Working]);
    store.set_status(id, status);
    store.take_changes();
}

fn op_rename(store: &mut TabStore, _model: &mut Model, rng: &mut Rng, live: &[TabId]) {
    if live.is_empty() {
        return;
    }
    let id = *rng.pick(live);
    let title = *rng.pick(&["", "x", "  ", "y"]);
    store.rename(id, title);
    store.take_changes();
}

#[test]
fn random_operations_keep_the_store_consistent_and_events_explain_the_rows() {
    let mut store = TabStore::new();
    let mut model = Model::default();
    let mut rng = Rng::new(0x5EED_2026_1124_0001);
    for _ in 0..3000 {
        random_op(&mut store, &mut model, &mut rng);
        assert_consistent(&store, &model);
    }
}
