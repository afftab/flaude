//! Tab model and `TabStore` (SPEC §7.1). Pure data: the live AppKit view and the Ghostty
//! surface of each tab live in the controller, keyed by `TabId`. Main-thread only.
//!
//! Every mutation records typed [`StoreChange`] events (SPEC §7.1.3a); `SharedStore`
//! delivers them to observers after the mutation, with no borrow held.

use crate::agent_detect::title::{cwd_title, resolve_title};
use crate::status::TabStatus;
use flaude_ctl::jobs::state::JobState;
use flaude_proto::status::SubAgent;
use flaude_proto::{AgentKind, AgentPhase, Awaiting, BackgroundTask};
use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TabId(pub uuid::Uuid);

impl TabId {
    pub fn new() -> TabId {
        TabId(uuid::Uuid::new_v4())
    }
}

impl Default for TabId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for TabId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

/// The agent-derived parts of a tab that the sidebar shows (SPEC §3.8).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentInfo {
    /// Which agent runs in the tab (glyph, SPEC §3.8.2).
    pub kind: AgentKind,
    /// The agent's phase (subtitle, SPEC §3.8.3), independent of the bell/done marks.
    pub phase: AgentPhase,
    /// Agent session title; wins over the terminal title, loses to a rename (SPEC §3.8.1).
    pub session_title: Option<String>,
    /// Last tool the agent used; drives the activity subtitle (SPEC §3.8.3).
    pub last_tool: Option<String>,
    /// What a `NeedsInput` phase waits for (SPEC §3.8.3).
    pub awaiting: Option<Awaiting>,
    /// Sub-agents running under the tab's agent, in start order (SPEC §3.9.2).
    pub subagents: Vec<SubAgentInfo>,
    /// Background work the agent waits on after its turn ended (SPEC §3.12.2): types only.
    /// Non-empty while the phase is `Working` only because of that work.
    pub background: Vec<BackgroundTask>,
    /// The session transcript file the hooks named (SPEC §3.18): a path, never content.
    pub transcript: Option<String>,
}

/// What the sidebar shows about one sub-agent (SPEC §3.9.2); timing state stays in the reducer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubAgentInfo {
    /// Hook `agent_id`.
    pub id: String,
    /// Hook `agent_type` (e.g. `Explore`); `None` when not reported.
    pub kind: Option<String>,
    pub phase: AgentPhase,
    /// Last tool the sub-agent used (the activity part of its label, SPEC §3.9.4).
    pub last_tool: Option<String>,
    /// What a `NeedsInput` phase waits for.
    pub awaiting: Option<Awaiting>,
    /// The sub-agent's own transcript file, once a `SubagentStop` named it (SPEC §3.18).
    pub transcript: Option<String>,
}

impl From<&SubAgent> for SubAgentInfo {
    fn from(child: &SubAgent) -> SubAgentInfo {
        SubAgentInfo {
            id: child.id.clone(),
            kind: child.kind.clone(),
            phase: child.phase,
            last_tool: child.last_tool.clone(),
            awaiting: child.awaiting,
            transcript: child.transcript.clone(),
        }
    }
}

/// Number of hues in the tab palette (SPEC §3.16.1).
pub const HUE_COUNT: u8 = 8;

/// A tab's colour (SPEC §3.16): the palette slot the user chose, and the slot every view
/// draws — the explicit one when there is one, else the assigned one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TabColor {
    /// The slot chosen in **Color ▸**, if any; `None` means Automatic.
    pub explicit: Option<u8>,
    /// The hue the row, the accent bar and the header dot use (0..`HUE_COUNT`).
    pub slot: u8,
}

impl TabColor {
    pub fn automatic(slot: u8) -> TabColor {
        TabColor {
            explicit: None,
            slot,
        }
    }
}

/// The palette slot a new tab gets (SPEC §3.16.2): its parent's hue (a group reads as one
/// project), else the first slot no open tab uses, else round-robin once all are taken.
pub fn assign_hue(used: &[u8], parent: Option<u8>) -> u8 {
    if let Some(parent) = parent {
        return parent;
    }
    for slot in 0..HUE_COUNT {
        if !used.contains(&slot) {
            return slot;
        }
    }
    (used.len() % usize::from(HUE_COUNT)) as u8
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: TabId,
    pub custom_title: Option<String>,
    pub auto_title: String,
    pub cwd: PathBuf,
    pub status: TabStatus,
    pub unread: bool,
    /// `Some(code)` once the shell process exited (exit banner state).
    pub exited: Option<u32>,
    /// The tab this one was spawned under (SPEC §3.9.5); `None` for a top-level tab.
    pub parent: Option<TabId>,
    /// What the sidebar shows about the tab's agent; default = plain shell (SPEC §3.8.4).
    pub agent: AgentInfo,
    /// A bookmark for a directory (SPEC §3.17.1): always restored, never keeps a shell.
    pub pinned: bool,
    /// The directory a pinned tab returns to; `None` while the tab is not pinned.
    pub pin_cwd: Option<PathBuf>,
    /// The tab's palette slot (SPEC §3.16).
    pub color: TabColor,
    /// The worker job the tab runs (SPEC §3.19.6): `Some(id)` when the tab was opened by
    /// `flaude-ctl spawn`, whose `tab.new` run text names the job. Runtime only: a restored
    /// tab has none, because the job folder does not belong to the session (§3.19.3).
    pub job: Option<u64>,
    /// The job's computed state (SPEC §3.19.4c), kept current by the jobs watcher. `None`
    /// until the first probe after the tab was seen.
    pub job_state: Option<JobState>,
}

impl Tab {
    pub fn new(id: TabId, cwd: PathBuf) -> Tab {
        let auto_title = default_title(&cwd);
        Tab {
            id,
            custom_title: None,
            auto_title,
            cwd,
            status: TabStatus::Idle,
            unread: false,
            exited: None,
            parent: None,
            agent: AgentInfo::default(),
            pinned: false,
            pin_cwd: None,
            color: TabColor::default(),
            job: None,
            job_state: None,
        }
    }

    /// Display title (SPEC §3.8.1, §3.10.3): the rename, else the agent session title, else
    /// the terminal title (cleaned while an agent is known), else the working-directory
    /// basename. Resolved by `agent_detect::title::resolve_title`; borrowed unless cleaning.
    pub fn title(&self) -> Cow<'_, str> {
        resolve_title(
            self.custom_title.as_deref(),
            self.agent.session_title.as_deref(),
            self.agent.kind,
            &self.auto_title,
            &self.cwd,
        )
    }
}

fn default_title(cwd: &Path) -> String {
    cwd_title(cwd).into_owned()
}

/// Which parts of a tab an `Updated` event touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fields(u16);

impl Fields {
    pub const TITLE: Fields = Fields(1);
    pub const CWD: Fields = Fields(2);
    pub const STATUS: Fields = Fields(4);
    pub const EXITED: Fields = Fields(8);
    /// The agent kind, phase, session title or last tool changed (SPEC §3.8).
    pub const AGENT: Fields = Fields(16);
    /// The sub-agent list of the tab changed: rows were added, removed or reordered (SPEC §3.9).
    pub const CHILDREN: Fields = Fields(32);
    /// The tab's parent changed (promoted or detached), so its row anatomy changes (SPEC §3.9.5).
    pub const PARENT: Fields = Fields(64);
    /// The tab was pinned or unpinned (SPEC §3.17): its group and its glyph change.
    pub const PIN: Fields = Fields(128);
    /// The tab's palette slot changed (SPEC §3.16).
    pub const COLOR: Fields = Fields(256);

    pub fn contains(self, other: Fields) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether the two sets share any field.
    pub fn intersects(self, other: Fields) -> bool {
        self.0 & other.0 != 0
    }

    /// These fields without `other`'s.
    pub fn without(self, other: Fields) -> Fields {
        Fields(self.0 & !other.0)
    }
}

impl std::ops::BitOr for Fields {
    type Output = Fields;

    fn bitor(self, other: Fields) -> Fields {
        Fields(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for Fields {
    fn bitor_assign(&mut self, other: Fields) {
        self.0 |= other.0;
    }
}

/// Whether two sub-agent lists name the same children in the same order (their state may
/// differ): decides whether rows were added, removed or reordered.
fn same_children(before: &[SubAgentInfo], after: &[SubAgentInfo]) -> bool {
    let before_ids = before.iter().map(|child| child.id.as_str());
    let after_ids = after.iter().map(|child| child.id.as_str());
    before_ids.eq(after_ids)
}

/// A typed store change (SPEC §7.1.3a). Indexes refer to the order *after* the change,
/// except `Removed`, whose index is where the tab used to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreChange {
    Inserted(usize),
    Removed(usize),
    Moved {
        from: usize,
        to: usize,
    },
    Updated(TabId, Fields),
    Activated {
        old: Option<TabId>,
        new: Option<TabId>,
    },
}

/// Where a dragged tab is dropped (SPEC §3.9.5): before another tab's row, or below the
/// last row (the end of the top-level list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropSpot {
    Before(TabId),
    End,
}

/// Whether a move from `position` within `count` siblings by `offset` lands somewhere
/// else: the one rule [`TabStore::move_by`] applies and [`TabStore::can_move_by`] predicts
/// (the Move Tab Up / Down menu items, SPEC §6.5).
fn move_changes_order(position: usize, count: usize, offset: isize) -> bool {
    let last = count as isize - 1;
    let target = (position as isize + offset).clamp(0, last) as usize;
    target != position
}

/// The sidebar order of `tabs` (SPEC §3.9.5): every top-level tab, then the tabs spawned
/// under it in creation order. This is also the order of ⌘1..9, ⌃Tab and the ⌘ number hints.
pub fn flattened_order(tabs: &[Tab]) -> Vec<TabId> {
    let mut order = Vec::with_capacity(tabs.len());
    for root in tabs.iter().filter(|tab| tab.parent.is_none()) {
        order.push(root.id);
        order.extend(
            tabs.iter()
                .filter(|tab| tab.parent == Some(root.id))
                .map(|tab| tab.id),
        );
    }
    order
}

#[derive(Default)]
pub struct TabStore {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    /// Most recently used first. Contains every live tab exactly once.
    mru: Vec<TabId>,
    pending: Vec<StoreChange>,
}

impl TabStore {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active(&self) -> Option<TabId> {
        self.active
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active?;
        self.get(id)
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Position in the sidebar order (every real tab counts, nested or not).
    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.order().iter().position(|entry| *entry == id)
    }

    /// The sidebar order of the store's tabs (SPEC §3.9.5).
    pub fn order(&self) -> Vec<TabId> {
        flattened_order(&self.tabs)
    }

    /// Position in the backing list, which is kept in sidebar order.
    fn position(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    #[cfg(test)]
    pub fn mru(&self) -> &[TabId] {
        &self.mru
    }

    pub fn take_changes(&mut self) -> Vec<StoreChange> {
        std::mem::take(&mut self.pending)
    }

    fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn record_update(&mut self, id: TabId, fields: Fields) {
        self.pending.push(StoreChange::Updated(id, fields));
    }

    /// Append a top-level tab and return its index. Activation is a separate step.
    /// `None` when a tab with this id is already live: nothing is added (a corrupt
    /// `state.json` may list an id twice).
    pub fn add(&mut self, tab: Tab) -> Option<usize> {
        self.add_with_parent(tab, None)
    }

    /// The parent a new tab nests under (SPEC §3.9.5): an unknown id means top level; a
    /// parent that is itself nested resolves to its top-level ancestor (one level only). A
    /// pinned tab never gets children (SPEC §3.17.2): the new tab is top level instead.
    pub fn resolve_parent(&self, parent: Option<TabId>) -> Option<TabId> {
        let id = parent?;
        let tab = self.get(id)?;
        if tab.pinned {
            return None;
        }
        match tab.parent {
            Some(root) => Some(root),
            None => Some(id),
        }
    }

    /// Add a tab nested under `parent` (resolved with [`Self::resolve_parent`]) and return
    /// its index. A spawned tab is appended after the parent's existing children and takes
    /// its parent's hue (SPEC §3.16.2); a top-level tab gets the first unused slot. `None`
    /// when a tab with this id is already live: nothing is added.
    pub fn add_with_parent(&mut self, mut tab: Tab, parent: Option<TabId>) -> Option<usize> {
        if self.get(tab.id).is_some() {
            return None;
        }
        tab.parent = self.resolve_parent(parent);
        if tab.color.explicit.is_none() {
            let used = self.used_hues();
            let parent_hue = tab
                .parent
                .and_then(|id| self.get(id))
                .map(|tab| tab.color.slot);
            tab.color = TabColor::automatic(assign_hue(&used, parent_hue));
        } else {
            tab.color.slot = tab.color.explicit.unwrap_or_default();
        }
        let index = self.insertion_index(tab.parent);
        let id = tab.id;
        self.tabs.insert(index, tab);
        self.mru.push(id);
        self.pending.push(StoreChange::Inserted(index));
        Some(index)
    }

    /// The palette slots the open tabs use.
    fn used_hues(&self) -> Vec<u8> {
        self.tabs.iter().map(|tab| tab.color.slot).collect()
    }

    /// Index just past the last pinned tab (the pinned group is a prefix of the list,
    /// SPEC §3.17.2).
    fn pinned_end(&self) -> usize {
        self.tabs
            .iter()
            .position(|tab| !tab.pinned)
            .unwrap_or(self.tabs.len())
    }

    /// Where a new tab with `parent` goes: the end of the list, or right after the parent's
    /// last child.
    fn insertion_index(&self, parent: Option<TabId>) -> usize {
        let Some(parent) = parent else {
            return self.tabs.len();
        };
        let Some(start) = self.position(parent) else {
            return self.tabs.len();
        };
        let mut index = start + 1;
        while self
            .tabs
            .get(index)
            .is_some_and(|tab| tab.parent == Some(parent))
        {
            index += 1;
        }
        index
    }

    /// Make `id` the active tab. Clears unread and bell/done status (SPEC §7.2.2).
    /// Returns `false` if the tab does not exist.
    pub fn select(&mut self, id: TabId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.mru.retain(|entry| *entry != id);
        self.mru.insert(0, id);
        self.clear_attention(id);
        let old = self.active;
        if old != Some(id) {
            self.active = Some(id);
            self.pending
                .push(StoreChange::Activated { old, new: Some(id) });
        }
        true
    }

    fn clear_attention(&mut self, id: TabId) {
        let Some(tab) = self.get_mut(id) else { return };
        let next_status = tab.status.on_activate();
        let changed = tab.status != next_status || tab.unread;
        tab.status = next_status;
        tab.unread = false;
        if changed {
            self.record_update(id, Fields::STATUS);
        }
    }

    /// Remove a tab (SPEC §7.2.3, §3.9.5). Closing a parent promotes its spawned tabs to top
    /// level at the parent's position, in their existing order; closing a spawned tab removes
    /// only it. If it was active, nothing is active afterwards and the tab to activate next
    /// is returned: the MRU neighbour, else the one that slid into its slot, else the
    /// previous one.
    pub fn close(&mut self, id: TabId) -> Option<TabId> {
        let index = self.position(id)?;
        let promoted: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|tab| tab.parent == Some(id))
            .map(|tab| tab.id)
            .collect();
        for tab in self.tabs.iter_mut() {
            if tab.parent == Some(id) {
                tab.parent = None;
            }
        }
        self.tabs.remove(index);
        self.mru.retain(|entry| *entry != id);
        self.pending.push(StoreChange::Removed(index));
        for child in promoted {
            self.record_update(child, Fields::PARENT);
        }
        if self.active != Some(id) {
            return None;
        }
        self.active = None;
        self.pending.push(StoreChange::Activated {
            old: Some(id),
            new: None,
        });
        self.neighbor_after_close(index)
    }

    fn neighbor_after_close(&self, closed_index: usize) -> Option<TabId> {
        if let Some(recent) = self.mru.first() {
            return Some(*recent);
        }
        if let Some(tab) = self.tabs.get(closed_index) {
            return Some(tab.id);
        }
        let previous = closed_index.checked_sub(1)?;
        self.tabs.get(previous).map(|tab| tab.id)
    }

    /// Move a tab by `offset` positions among its siblings (SPEC §3.9.5): a top-level tab
    /// moves together with its spawned tabs, a spawned tab moves only within its parent's
    /// children. A top-level tab moves inside its own group only — pinned tabs stay in the
    /// pinned group and the rest below the divider (SPEC §3.17.2). Returns `false` when the
    /// move changes nothing.
    pub fn move_by(&mut self, id: TabId, offset: isize) -> bool {
        let Some(tab) = self.get(id) else {
            return false;
        };
        let siblings = self.siblings_of(tab);
        let Some(position) = siblings.iter().position(|entry| *entry == id) else {
            return false;
        };
        let last = siblings.len() as isize - 1;
        let target = (position as isize + offset).clamp(0, last) as usize;
        if !move_changes_order(position, siblings.len(), offset) {
            return false;
        }
        if offset > 0 {
            // Moving down: land after the sibling at `target`, i.e. before the next one.
            return match siblings.get(target + 1) {
                Some(next) => self.place_relative(id, *next),
                None => self.move_to_sibling_end(id),
            };
        }
        self.place_relative(id, siblings[target])
    }

    /// Whether moving `id` by `offset` among its siblings would change the order — the
    /// Move Tab Up / Move Tab Down menu items (SPEC §6.5). The same rule
    /// [`TabStore::move_by`] applies.
    pub fn can_move_by(&self, id: TabId, offset: isize) -> bool {
        let Some(tab) = self.get(id) else {
            return false;
        };
        let siblings = self.siblings_of(tab);
        let Some(position) = siblings.iter().position(|entry| *entry == id) else {
            return false;
        };
        move_changes_order(position, siblings.len(), offset)
    }

    /// The tabs a move or a drop may place `tab` among: its siblings, inside its own group
    /// (pinned or not), so a move never crosses the divider (SPEC §3.17.2).
    fn siblings_of(&self, tab: &Tab) -> Vec<TabId> {
        self.tabs
            .iter()
            .filter(|other| other.parent == tab.parent && other.pinned == tab.pinned)
            .map(|other| other.id)
            .collect()
    }

    /// Whether `dragged` may be dropped at `spot`: drag reorders among siblings only, a
    /// spawned tab cannot be dropped at top level (SPEC §3.9.5), and a pinned tab never
    /// leaves the pinned group (SPEC §3.17.2). The gap above the first unpinned tab counts
    /// as the end of the pinned group for a pinned drag, and the gap below the last row as
    /// the end of its parent's children for a spawned tab whose group is the last one.
    pub fn can_drop(&self, dragged: TabId, spot: DropSpot) -> bool {
        let Some(tab) = self.get(dragged) else {
            return false;
        };
        match spot {
            DropSpot::End => match tab.parent {
                None => !tab.pinned,
                Some(parent) => self.group_is_last(parent),
            },
            DropSpot::Before(target) => self.can_drop_before(tab, target),
        }
    }

    /// Whether the dragged tab may be dropped just above `target`.
    fn can_drop_before(&self, dragged: &Tab, target: TabId) -> bool {
        if dragged.id == target {
            return false;
        }
        let Some(target_tab) = self.get(target) else {
            return false;
        };
        match dragged.parent {
            // A pinned tab goes before another pinned one, or below the last of them.
            None if dragged.pinned => target_tab.pinned || self.below_last_pinned(target),
            // Any other top-level tab goes before one on its own side of the divider.
            None => target_tab.parent.is_none() && !target_tab.pinned,
            // A spawned tab stays among its siblings, or ends its parent's children.
            Some(parent) => target_tab.parent == Some(parent) || self.group_follows(parent, target),
        }
    }

    /// Whether the gap above `target` is the end of the pinned group: `target` is the first
    /// unpinned tab, so a pinned tab dropped there goes below the last pinned one.
    fn below_last_pinned(&self, target: TabId) -> bool {
        self.position(target) == Some(self.pinned_end())
    }

    /// Whether `parent`'s group is the last one, so the gap below the last row of the table
    /// is the end of its children.
    fn group_is_last(&self, parent: TabId) -> bool {
        self.group_range(parent)
            .is_some_and(|range| range.end == self.tabs.len())
    }

    /// Drop `dragged` at `spot`, if [`Self::can_drop`] allows it.
    pub fn drop_at(&mut self, dragged: TabId, spot: DropSpot) -> bool {
        if !self.can_drop(dragged, spot) {
            return false;
        }
        match spot {
            DropSpot::End => self.move_to_sibling_end(dragged),
            DropSpot::Before(target) => {
                let pinned_to_end = self
                    .get(dragged)
                    .is_some_and(|tab| tab.pinned && tab.parent.is_none())
                    && self.below_last_pinned(target);
                if pinned_to_end {
                    self.move_to_sibling_end(dragged)
                } else {
                    self.place_before(dragged, target)
                }
            }
        }
    }

    /// Promote a spawned tab to top level, right after its former parent (SPEC §3.9.5).
    /// Returns `false` for an unknown or already top-level tab.
    pub fn detach(&mut self, id: TabId) -> bool {
        let Some(parent) = self.get(id).and_then(|tab| tab.parent) else {
            return false;
        };
        let Some(from) = self.position(id) else {
            return false;
        };
        self.tabs[from].parent = None;
        let tab = self.tabs.remove(from);
        // A root cannot sit between another root and its children: it goes right after the
        // former parent's whole group.
        let to = self
            .group_range(parent)
            .map_or(self.tabs.len(), |range| range.end);
        self.tabs.insert(to, tab);
        if from != to {
            self.pending.push(StoreChange::Moved { from, to });
        }
        self.record_update(id, Fields::PARENT);
        true
    }

    /// The range of a tab's group in the backing list: a top-level tab plus its spawned
    /// tabs, or the tab alone when it is itself nested.
    pub fn group_range(&self, id: TabId) -> Option<std::ops::Range<usize>> {
        let start = self.position(id)?;
        let tab = self.tabs.get(start)?;
        if tab.parent.is_some() {
            return Some(start..start + 1);
        }
        let mut end = start + 1;
        while self.tabs.get(end).is_some_and(|tab| tab.parent == Some(id)) {
            end += 1;
        }
        Some(start..end)
    }

    /// Whether `target` is the top-level tab whose group follows `parent`'s group, i.e. a
    /// drop just above it means "the end of `parent`'s children".
    fn group_follows(&self, parent: TabId, target: TabId) -> bool {
        let is_root = self.get(parent).is_some_and(|tab| tab.parent.is_none());
        let Some(end) = self.group_range(parent).map(|range| range.end) else {
            return false;
        };
        is_root && self.position(target) == Some(end)
    }

    /// Place `dragged` before `target`, having checked that the move is allowed.
    fn place_before(&mut self, dragged: TabId, target: TabId) -> bool {
        let parent = self.get(dragged).and_then(|tab| tab.parent);
        match parent {
            None => self.move_group_before(dragged, target),
            Some(parent) => {
                let target_parent = self.get(target).and_then(|tab| tab.parent);
                if target_parent == Some(parent) {
                    self.move_child_before(dragged, target)
                } else if self.group_follows(parent, target) {
                    self.move_child_to_end(dragged, parent)
                } else {
                    false
                }
            }
        }
    }

    /// Place `id` before its sibling `anchor` (both share a parent, or both are top level).
    fn place_relative(&mut self, id: TabId, anchor: TabId) -> bool {
        match self.get(id).and_then(|tab| tab.parent) {
            None => self.move_group_before(id, anchor),
            Some(_) => self.move_child_before(id, anchor),
        }
    }

    /// Move `id` to the end of its own group: the pinned group for a pinned tab, the whole
    /// list for any other top-level tab, the parent's children for a spawned tab.
    fn move_to_sibling_end(&mut self, id: TabId) -> bool {
        match self.get(id).and_then(|tab| tab.parent) {
            None => {
                let end = if self.get(id).is_some_and(|tab| tab.pinned) {
                    self.pinned_end()
                } else {
                    self.tabs.len()
                };
                self.move_group_to_index(id, end)
            }
            Some(parent) => self.move_child_to_end(id, parent),
        }
    }

    /// Move a spawned tab before its sibling `target`. Already right before it, the
    /// move changes nothing and is not reported.
    fn move_child_before(&mut self, dragged: TabId, target: TabId) -> bool {
        let Some(from) = self.position(dragged) else {
            return false;
        };
        let Some(mut to) = self.position(target) else {
            return false;
        };
        if from < to {
            to -= 1;
        }
        if from == to {
            return false;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.pending.push(StoreChange::Moved { from, to });
        true
    }

    /// Move a spawned tab to the end of its parent's children.
    fn move_child_to_end(&mut self, dragged: TabId, parent: TabId) -> bool {
        let Some(end) = self.group_range(parent).map(|range| range.end) else {
            return false;
        };
        let Some(from) = self.position(dragged) else {
            return false;
        };
        if from + 1 == end {
            return false;
        }
        let tab = self.tabs.remove(from);
        let to = end - 1;
        self.tabs.insert(to, tab);
        self.pending.push(StoreChange::Moved { from, to });
        true
    }

    /// Move a top-level tab's group before `target`'s group.
    fn move_group_before(&mut self, dragged: TabId, target: TabId) -> bool {
        let Some(from_range) = self.group_range(dragged) else {
            return false;
        };
        let Some(target_range) = self.group_range(target) else {
            return false;
        };
        if from_range.end == target_range.start {
            return false;
        }
        let group: Vec<Tab> = self.tabs.drain(from_range.clone()).collect();
        let to = if from_range.start < target_range.start {
            target_range.start - group.len()
        } else {
            target_range.start
        };
        self.tabs.splice(to..to, group);
        self.pending.push(StoreChange::Moved {
            from: from_range.start,
            to,
        });
        true
    }

    /// Move a top-level tab's group so that it starts at `to` in the final list.
    fn move_group_to_index(&mut self, dragged: TabId, to: usize) -> bool {
        let Some(range) = self.group_range(dragged) else {
            return false;
        };
        if range.end == to || range.start == to {
            return false;
        }
        let group: Vec<Tab> = self.tabs.drain(range.clone()).collect();
        let to = if range.start < to {
            to - group.len()
        } else {
            to
        };
        self.tabs.splice(to..to, group);
        self.pending.push(StoreChange::Moved {
            from: range.start,
            to,
        });
        true
    }

    /// Empty string clears the custom title (SPEC §7.2.5).
    pub fn rename(&mut self, id: TabId, title: &str) {
        let wanted = title.trim();
        let new_title = if wanted.is_empty() {
            None
        } else {
            Some(wanted.to_string())
        };
        let Some(tab) = self.get_mut(id) else { return };
        if tab.custom_title == new_title {
            return;
        }
        tab.custom_title = new_title;
        self.record_update(id, Fields::TITLE);
    }

    /// Pin `id` (SPEC §3.17.1): store the current directory as the place it returns to,
    /// promote its spawned tabs to top level (as closing it would, §3.9.5) and move it to
    /// the end of the pinned group. Pinning a pinned tab again only moves its bookmark to
    /// the current directory ([`Self::refresh_pin_cwd`]). Returns `false` for an unknown
    /// tab, or a pinned one whose bookmark already is its current directory.
    pub fn pin(&mut self, id: TabId) -> bool {
        let Some(tab) = self.get(id) else {
            return false;
        };
        if tab.pinned {
            return self.refresh_pin_cwd(id);
        }
        let cwd = tab.cwd.clone();
        let had_parent = tab.parent.is_some();
        let children: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|tab| tab.parent == Some(id))
            .map(|tab| tab.id)
            .collect();
        for tab in self.tabs.iter_mut() {
            if tab.parent == Some(id) {
                tab.parent = None;
            }
        }
        let from = self.position(id).expect("the tab is live");
        // Count the group before this tab joins it: it is still part of the rest here.
        let to = self.pinned_end();
        self.tabs[from].pinned = true;
        self.tabs[from].pin_cwd = Some(cwd);
        self.tabs[from].parent = None;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if from != to {
            self.pending.push(StoreChange::Moved { from, to });
        }
        for child in children {
            self.record_update(child, Fields::PARENT);
        }
        if had_parent {
            self.record_update(id, Fields::PARENT);
        }
        self.record_update(id, Fields::PIN);
        true
    }

    /// Point a pinned tab's bookmark at its current directory: "pinning again later
    /// updates it" (SPEC §3.17.1). Returns `false` when the bookmark already is that
    /// directory.
    fn refresh_pin_cwd(&mut self, id: TabId) -> bool {
        let Some(tab) = self.get_mut(id) else {
            return false;
        };
        if tab.pin_cwd.as_deref() == Some(tab.cwd.as_path()) {
            return false;
        }
        tab.pin_cwd = Some(tab.cwd.clone());
        self.record_update(id, Fields::PIN);
        true
    }

    /// Unpin `id` (SPEC §3.17.1): forget the bookmark and move the tab to the end of the
    /// rest, below the divider. Returns `false` for an unknown or unpinned tab.
    pub fn unpin(&mut self, id: TabId) -> bool {
        let Some(from) = self.position(id) else {
            return false;
        };
        if !self.tabs[from].pinned {
            return false;
        }
        self.tabs[from].pinned = false;
        self.tabs[from].pin_cwd = None;
        let tab = self.tabs.remove(from);
        let to = self.tabs.len();
        self.tabs.insert(to, tab);
        if from != to {
            self.pending.push(StoreChange::Moved { from, to });
        }
        self.record_update(id, Fields::PIN);
        true
    }

    /// Choose a palette slot, or go back to Automatic (SPEC §3.16.2). Returns `false` when
    /// the value did not change.
    pub fn set_color(&mut self, id: TabId, explicit: Option<u8>) -> bool {
        let Some(tab) = self.get(id) else {
            return false;
        };
        if tab.color.explicit == explicit {
            return false;
        }
        let parent_hue = tab
            .parent
            .and_then(|parent| self.get(parent))
            .map(|tab| tab.color.slot);
        let used: Vec<u8> = self
            .tabs
            .iter()
            .filter(|tab| tab.id != id)
            .map(|tab| tab.color.slot)
            .collect();
        let Some(tab) = self.get_mut(id) else {
            return false;
        };
        tab.color.explicit = explicit;
        tab.color.slot = explicit.unwrap_or_else(|| assign_hue(&used, parent_hue));
        self.record_update(id, Fields::COLOR);
        true
    }

    /// Store a new terminal title. Returns `true` if the displayed title changed (SPEC
    /// §7.1.3e): a change that only moves an agent's status glyph updates nothing.
    pub fn set_auto_title(&mut self, id: TabId, title: &str) -> bool {
        let Some(tab) = self.get_mut(id) else {
            return false;
        };
        if tab.auto_title == title {
            return false;
        }
        let shown_before = tab.title().into_owned();
        tab.auto_title = title.to_string();
        if tab.title() == shown_before.as_str() {
            return false;
        }
        self.record_update(id, Fields::TITLE);
        true
    }

    /// The program that set the terminal title is gone (an agent exited, SPEC §3.10.1): show
    /// the working-directory basename until a new title arrives.
    pub fn forget_terminal_title(&mut self, id: TabId) {
        let Some(cwd) = self.get(id).map(|tab| tab.cwd.clone()) else {
            return;
        };
        let fallback = cwd_title(&cwd);
        self.set_auto_title(id, &fallback);
    }

    /// Store what the sidebar shows about a tab's agent (SPEC §3.8). Identical values are
    /// dropped (SPEC §7.1.3e); `TITLE` is included when the resolved display title changed and
    /// `CHILDREN` when the sub-agent rows changed (SPEC §3.9).
    pub fn set_agent(&mut self, id: TabId, agent: AgentInfo) -> bool {
        let Some(tab) = self.get_mut(id) else {
            return false;
        };
        if tab.agent == agent {
            return false;
        }
        let title_before = tab.title().to_string();
        let children_changed = !same_children(&tab.agent.subagents, &agent.subagents);
        tab.agent = agent;
        let mut fields = Fields::AGENT;
        if tab.title() != title_before {
            fields |= Fields::TITLE;
        }
        if children_changed {
            fields |= Fields::CHILDREN;
        }
        self.record_update(id, fields);
        true
    }

    /// Returns `true` if the value changed.
    pub fn set_cwd(&mut self, id: TabId, cwd: PathBuf) -> bool {
        let Some(tab) = self.get_mut(id) else {
            return false;
        };
        if tab.cwd == cwd {
            return false;
        }
        tab.cwd = cwd;
        self.record_update(id, Fields::CWD);
        true
    }

    pub fn set_status(&mut self, id: TabId, status: TabStatus) {
        let is_active = self.active == Some(id);
        let Some(tab) = self.get_mut(id) else { return };
        if tab.status == status {
            return;
        }
        tab.status = status;
        if !is_active && status != TabStatus::Idle {
            tab.unread = true;
        }
        self.record_update(id, Fields::STATUS);
    }

    /// Record a worker tab's job state (SPEC §3.19.6). Returns the state it replaced when
    /// the state changed (`None` when the tab does not exist or nothing changed), so the
    /// caller can react to the transition — a notification, say (SPEC §7.7.2).
    pub fn set_job_state(&mut self, id: TabId, state: JobState) -> Option<JobState> {
        let tab = self.get_mut(id)?;
        if tab.job_state == Some(state) {
            return None;
        }
        let previous = tab.job_state.replace(state);
        self.record_update(id, Fields::STATUS);
        previous
    }

    pub fn set_exited(&mut self, id: TabId, code: Option<u32>) {
        let Some(tab) = self.get_mut(id) else { return };
        if tab.exited == code {
            return;
        }
        tab.exited = code;
        self.record_update(id, Fields::EXITED);
    }

    /// Next/previous tab in sidebar order, wrapping around.
    pub fn neighbor(&self, offset: isize) -> Option<TabId> {
        let active = self.active?;
        let order = self.order();
        let current = order.iter().position(|entry| *entry == active)?;
        let count = order.len() as isize;
        let wrapped = (current as isize + offset).rem_euclid(count);
        order.get(wrapped as usize).copied()
    }

    /// 1-based index selection in sidebar order, as for ⌘1…⌘8.
    pub fn nth(&self, n: usize) -> Option<TabId> {
        let index = n.checked_sub(1)?;
        self.order().get(index).copied()
    }

    pub fn last(&self) -> Option<TabId> {
        self.order().last().copied()
    }
}

type Observer = Rc<dyn Fn(StoreChange)>;

/// Shared handle: the store plus its observer list. Observers run after the
/// mutation, with no borrow held, so they may read the store freely.
#[derive(Default)]
pub struct SharedStore {
    inner: RefCell<TabStore>,
    observers: RefCell<Vec<Observer>>,
}

impl SharedStore {
    pub fn new() -> Rc<SharedStore> {
        Rc::new(SharedStore::default())
    }

    pub fn subscribe(&self, observer: impl Fn(StoreChange) + 'static) {
        self.observers.borrow_mut().push(Rc::new(observer));
    }

    pub fn read<R>(&self, f: impl FnOnce(&TabStore) -> R) -> R {
        f(&self.inner.borrow())
    }

    pub fn update<R>(&self, f: impl FnOnce(&mut TabStore) -> R) -> R {
        let (result, changes) = {
            let mut store = self.inner.borrow_mut();
            let result = f(&mut store);
            (result, store.take_changes())
        };
        self.notify(changes);
        result
    }

    /// Tell every observer about each change, with no store borrow held.
    fn notify(&self, changes: Vec<StoreChange>) {
        if changes.is_empty() {
            return;
        }
        let observers: Vec<Observer> = self.observers.borrow().clone();
        for change in changes {
            for observer in &observers {
                observer(change);
            }
        }
    }
}

#[cfg(test)]
mod tests;
