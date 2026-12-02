//! Pure sidebar layout (SPEC §3.9.4): the tab/sub-agent tree as a flat list of rows, every
//! row's geometry and the guide path. Nothing here touches AppKit; the table and the row views
//! only draw this module's output, so every axis in the spec is asserted in one place.

use crate::tabs::{DropSpot, Tab, TabId};
use crate::theme::{self, Layout};
use flaude_proto::AgentPhase;

/// Identifies one row of the flattened tree. Rows are derived from the store, never stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKey {
    /// A tab's own row.
    Tab(TabId),
    /// A sub-agent row; the index is into `Tab.agent.subagents`.
    Child(TabId, usize),
    /// The `+N more` row of a tab whose running sub-agents overflow (SPEC §3.9.4).
    More(TabId),
}

/// The row anatomies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A top-level tab's own two-line row: it has agent activity or a folder worth naming
    /// (SPEC §3.4.1).
    Tab,
    /// A top-level tab's one-line row: nothing to say under the title.
    Line,
    /// A spawned tab nested under a parent (SPEC §3.9.5): the nested anatomy at 40 pt.
    Spawned,
    Child,
    More,
}

impl RowKey {
    /// The anatomy class of the row. A real tab's row is `Tab`; whether it is nested comes
    /// from the tab itself ([`kind_of`]).
    pub fn kind(self) -> RowKind {
        match self {
            RowKey::Tab(_) => RowKind::Tab,
            RowKey::Child(..) => RowKind::Child,
            RowKey::More(_) => RowKind::More,
        }
    }

    /// The tab a click on this row selects: children select their parent (SPEC §3.9.4).
    pub fn tab(self) -> TabId {
        match self {
            RowKey::Tab(id) | RowKey::Child(id, _) | RowKey::More(id) => id,
        }
    }
}

/// The anatomy of a real tab's row: a spawned tab's nested anatomy, or a root row that is two
/// lines only when its second line says something ([`super::row::has_second_line`]).
pub fn kind_of(tab: &Tab, layout: &Layout) -> RowKind {
    if tab.parent.is_some() {
        RowKind::Spawned
    } else if super::row::has_second_line(tab, layout) {
        RowKind::Tab
    } else {
        RowKind::Line
    }
}

/// Where a drop on `key` lands (SPEC §3.9.4, §3.9.5): before a real tab's row, never before a
/// sub-agent row. The store decides whether the move is allowed.
pub fn drop_spot(key: Option<RowKey>) -> Option<DropSpot> {
    match key {
        Some(RowKey::Tab(id)) => Some(DropSpot::Before(id)),
        _ => None,
    }
}

/// Presentation options the tree layout depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub layout: Layout,
}

impl Options {
    /// The options currently in effect.
    pub fn current() -> Options {
        Options {
            layout: theme::layout(),
        }
    }
}

/// Which sub-agents of `tab` get a row (indices into `tab.agent.subagents`) and how many are
/// summed up by a `+N more` row. More than [`theme::MAX_VISIBLE_RUNNING`] running sub-agents
/// show [`theme::OVERFLOW_ROWS`] rows plus `+N more`; finished ones always get their row.
pub fn visible_children(tab: &Tab) -> (Vec<usize>, usize) {
    let running = tab
        .agent
        .subagents
        .iter()
        .filter(|child| child.phase != AgentPhase::Done)
        .count();
    let overflowing = running > theme::MAX_VISIBLE_RUNNING;
    let mut visible = Vec::new();
    let mut running_shown = 0;
    let mut hidden = 0;
    for (index, child) in tab.agent.subagents.iter().enumerate() {
        let is_running = child.phase != AgentPhase::Done;
        let skip = overflowing && is_running && running_shown >= theme::OVERFLOW_ROWS;
        if skip {
            hidden += 1;
            continue;
        }
        if is_running {
            running_shown += 1;
        }
        visible.push(index);
    }
    (visible, hidden)
}

/// The nested rows of one tab: its sub-agents, then `+N more` when some are hidden.
fn nested_rows(tab: &Tab, options: &Options) -> Vec<RowKey> {
    if !options.layout.show_subagents {
        return Vec::new();
    }
    let (visible, hidden) = visible_children(tab);
    let mut rows: Vec<RowKey> = visible
        .into_iter()
        .map(|index| RowKey::Child(tab.id, index))
        .collect();
    if hidden > 0 {
        rows.push(RowKey::More(tab.id));
    }
    rows
}

/// The tabs spawned under `parent`, in creation order.
fn spawned(tabs: &[Tab], parent: TabId) -> impl Iterator<Item = &Tab> {
    tabs.iter().filter(move |tab| tab.parent == Some(parent))
}

/// The flat row list for `tabs` (the sidebar's row model): each root, its spawned tabs (each
/// with its own sub-agent rows), then the root's sub-agent rows (SPEC §3.9.5).
pub fn row_keys(tabs: &[Tab], options: &Options) -> Vec<RowKey> {
    let mut rows = Vec::new();
    for root in tabs.iter().filter(|tab| tab.parent.is_none()) {
        rows.push(RowKey::Tab(root.id));
        for child in spawned(tabs, root.id) {
            rows.push(RowKey::Tab(child.id));
            rows.extend(nested_rows(child, options));
        }
        rows.extend(nested_rows(root, options));
    }
    rows
}

/// Height of one row including the gap below it: what the table stacks. A spawned tab is a
/// 40 pt row whatever the sidebar mode (SPEC §3.9.5), and so is a sub-agent row (§3.9.4).
pub fn cell_height(kind: RowKind) -> f64 {
    match kind {
        RowKind::Tab => theme::ROW_HEIGHT + theme::ROW_GAP,
        RowKind::Line => theme::ROW_HEIGHT_COMPACT + theme::ROW_GAP,
        RowKind::Spawned | RowKind::Child => theme::ROW_HEIGHT + theme::ROW_GAP,
        RowKind::More => theme::MORE_CELL_HEIGHT,
    }
}

/// The row's first text line, measured from the row's top. Root rows centre the line in
/// their pill (14 in compact mode); nested rows are always 13 (SPEC §3.9.4).
fn first_line_offset(kind: RowKind) -> f64 {
    match kind {
        RowKind::Line => theme::ROW_HEIGHT_COMPACT / 2.0,
        RowKind::Tab | RowKind::Spawned | RowKind::Child | RowKind::More => {
            theme::FIRST_LINE_CENTER
        }
    }
}

/// Horizontal axes of a row (points from the sidebar's left edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    /// Left edge of the state pill.
    pub pill_x: f64,
    /// Left edge of the glyph slot.
    pub glyph_x: f64,
    /// Left edge of the text.
    pub text_x: f64,
    /// Left edge of the 16 pt status slot; its centre is the status axis.
    pub status_x: f64,
}

impl Axes {
    /// The status axis: ring or dot centre, identical on every row (SPEC §3.9.4).
    pub fn status_center(&self) -> f64 {
        self.status_x + theme::TRAILING_SLOT / 2.0
    }
}

pub fn axes(kind: RowKind, width: f64) -> Axes {
    let (pill_x, pad_x) = match kind {
        RowKind::Tab | RowKind::Line => (theme::ROW_INSET_X, theme::ROW_PAD_X),
        RowKind::Spawned | RowKind::Child | RowKind::More => {
            (theme::NEST_PILL_X, theme::NEST_PAD_X)
        }
    };
    let pill_width = width - pill_x - theme::ROW_INSET_X;
    Axes {
        pill_x,
        glyph_x: pill_x + pad_x,
        text_x: pill_x + pad_x + theme::GLYPH_SLOT + theme::GLYPH_GAP,
        status_x: pill_x + pill_width - theme::ROW_PAD_X - theme::TRAILING_SLOT,
    }
}

/// One row's frame in list coordinates: `y` from the top of the content, height including
/// the gap below it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowFrame {
    pub key: RowKey,
    pub y: f64,
    pub height: f64,
    /// Centre of the first text line, from the top of the content.
    pub first_line: f64,
}

/// One corner where the guide turns towards a child's pill edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Elbow {
    /// First-line centre of the child row, from the top of the content.
    pub y: f64,
    /// Where the elbow meets the pill (`NEST_PILL_X`).
    pub end_x: f64,
    /// Vertical radius; the horizontal radius is clamped to the distance to `end_x`.
    pub radius: f64,
}

/// The guide of one tab group (SPEC §3.9.4): a vertical at `x` from `top` (below the parent's
/// glyph) down to the last child's first line, with one elbow per nested row.
#[derive(Clone, Debug, PartialEq)]
pub struct Guide {
    pub tab: TabId,
    pub x: f64,
    pub top: f64,
    pub elbows: Vec<Elbow>,
}

/// Everything the views need to draw the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarLayout {
    pub rows: Vec<RowFrame>,
    pub guides: Vec<Guide>,
    /// The hairline between the pinned group and the rest (SPEC §3.17.2), at its y in list
    /// coordinates. `None` when one of the two groups is empty.
    pub divider: Option<f64>,
}

/// Lay out `tabs`: row frames top to bottom, and one guide per root group. The guide starts
/// below the root's glyph and elbows into every nested row, spawned tab or sub-agent alike
/// (SPEC §3.9.4, §3.9.5).
pub fn layout(tabs: &[Tab], options: &Options) -> SidebarLayout {
    let mut out = SidebarLayout::default();
    let mut y = 0.0;
    let roots: Vec<&Tab> = tabs.iter().filter(|tab| tab.parent.is_none()).collect();
    // Pinned tabs are a prefix of the roots (SPEC §3.17.2): the divider follows the last one.
    let pinned = roots.iter().filter(|tab| tab.pinned).count();
    let divided = pinned > 0 && pinned < roots.len();
    for (index, root) in roots.iter().enumerate() {
        let group_top = y;
        let first_row = out.rows.len();
        push_row(
            &mut out,
            &mut y,
            RowKey::Tab(root.id),
            kind_of(root, &options.layout),
        );
        for child in spawned(tabs, root.id) {
            push_row(
                &mut out,
                &mut y,
                RowKey::Tab(child.id),
                kind_of(child, &options.layout),
            );
            for key in nested_rows(child, options) {
                push_row(&mut out, &mut y, key, key.kind());
            }
        }
        for key in nested_rows(root, options) {
            push_row(&mut out, &mut y, key, key.kind());
        }
        let nested = &out.rows[first_row + 1..];
        if !nested.is_empty() {
            out.guides.push(Guide {
                tab: root.id,
                x: theme::GUIDE_X,
                top: group_top + theme::GUIDE_TOP,
                elbows: elbows(nested),
            });
        }
        // The gap between two cells is `ROW_GAP`, centred on the cell boundary.
        if divided && index + 1 == pinned {
            out.divider = Some(y);
        }
    }
    out
}

/// Append one row at `y` and advance `y` past it.
fn push_row(out: &mut SidebarLayout, y: &mut f64, key: RowKey, kind: RowKind) {
    let height = cell_height(kind);
    out.rows.push(RowFrame {
        key,
        y: *y,
        height,
        first_line: *y + first_line_offset(kind),
    });
    *y += height;
}

fn elbows(rows: &[RowFrame]) -> Vec<Elbow> {
    rows.iter()
        .map(|row| Elbow {
            y: row.first_line,
            end_x: theme::NEST_PILL_X,
            radius: theme::GUIDE_RADIUS,
        })
        .collect()
}

#[cfg(test)]
mod tests;
