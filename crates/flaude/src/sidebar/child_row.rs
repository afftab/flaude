//! Nested row (SPEC §3.9.4): a one-line sub-agent row — the parent agent's mark in `text.faint`,
//! `<agent type> · <activity>` cut to its width as one string, and a status slot on the axis
//! every row shares. The same view draws a tab's `+N more` row. It owns no state and is never
//! selectable: the table maps a click on it to the parent tab. All geometry comes from
//! [`super::layout`].

use super::layout::{self, Axes, RowKey, RowKind};
use super::row::{
    RowVisual, TITLE_TRAILING_GAP, draw_mark, hide_mark, make_glyph_icon, make_label, make_pill,
    phase_label,
};
use crate::tabs::{SubAgentInfo, Tab, TabId};
use crate::theme::{self, Rgba};
use crate::widgets::{StatusKind, StatusView, animated, instant};
use flaude_proto::AgentPhase;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::CALayer;
use std::cell::{Cell, RefCell};

/// Label for a sub-agent that reported no `agent_type` (Claude's internal agents do not).
const UNTYPED_LABEL: &str = "Sub-agent";
/// Separator between a sub-agent's type and its activity.
/// Ends a title that was cut to fit its width.
const ELLIPSIS: &str = "…";

/// One styled run of a nested row's title.
pub type Run = (String, Rgba);

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// `runs` cut to `width` as one string and drawn in the row's title font (the same 12 pt
/// as every tab's title, SPEC §3.9.4).
pub fn title_label(runs: &[Run], width: f64) -> Retained<NSAttributedString> {
    let font = theme::fonts().title.clone();
    let fits = fit_runs(runs, width, |text| text_width(text, &font));
    attributed(&fits, &font)
}

/// `runs` cut to `width` and drawn in the 11 pt second-line font.
pub fn detail_label(runs: &[Run], width: f64) -> Retained<NSAttributedString> {
    let font = theme::fonts().path.clone();
    let fits = fit_runs(runs, width, |text| text_width(text, &font));
    attributed(&fits, &font)
}

/// The first line of a sub-agent's row: its type, like a tab's title.
pub fn child_title(child: &SubAgentInfo) -> Vec<Run> {
    let name = child
        .kind
        .as_deref()
        .filter(|kind| !kind.trim().is_empty())
        .unwrap_or(UNTYPED_LABEL);
    vec![(name.to_string(), theme::current().text_normal)]
}

/// The second line: what it is doing, like a tab's path/activity line.
pub fn child_detail(child: &SubAgentInfo) -> Vec<Run> {
    let muted = theme::current().text_muted;
    child_activity(child)
        .map(|activity| vec![(activity, muted)])
        .unwrap_or_default()
}

/// `runs` read as one string, cut at a character boundary to fit `width` with `…` at the end;
/// each kept character keeps its run's colour. AppKit's own tail truncation drops whole words
/// (`general-purpose · ` with the activity gone), which is why the cut is done here.
pub fn fit_runs(runs: &[Run], width: f64, measure: impl Fn(&str) -> f64) -> Vec<Run> {
    let whole: String = runs.iter().map(|(text, _)| text.as_str()).collect();
    if measure(&whole) <= width {
        return runs.to_vec();
    }
    let Some(keep) = fitting_chars(&whole, width, &measure) else {
        return Vec::new();
    };
    let kept = cut_at(whole.chars().take(keep).collect());
    let mut out: Vec<Run> = Vec::new();
    let mut rest: &[char] = &kept;
    for (text, color) in runs {
        let take = text.chars().count().min(rest.len());
        if take == 0 {
            break;
        }
        out.push((rest[..take].iter().collect(), *color));
        rest = &rest[take..];
    }
    match out.last_mut() {
        Some(last) => last.0.push_str(ELLIPSIS),
        None => return vec![(ELLIPSIS.to_string(), runs[0].1)],
    }
    out
}

/// How many leading characters of `text` still fit `width` once `…` follows them; `None` when
/// not even `…` fits. Binary search over character boundaries: the longest fitting prefix.
fn fitting_chars(text: &str, width: f64, measure: &dyn Fn(&str) -> f64) -> Option<usize> {
    if measure(ELLIPSIS) > width {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut low = 0;
    let mut high = chars.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        let candidate: String = chars[..mid]
            .iter()
            .copied()
            .chain(ELLIPSIS.chars())
            .collect();
        if measure(&candidate) <= width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    Some(low)
}

/// Drop a separator (and the spaces around it) from the end of a cut title.
fn cut_at(mut kept: Vec<char>) -> Vec<char> {
    let end = kept
        .iter()
        .rposition(|c| *c != ' ' && *c != '·')
        .map_or(0, |at| at + 1);
    kept.truncate(end);
    kept
}

/// Width of `text` drawn in `font`, in points.
fn text_width(text: &str, font: &NSFont) -> f64 {
    // SAFETY: the attribute-name static is a constant NSString; the dictionary holds an NSFont
    // under NSFontAttributeName, which is what the method expects.
    unsafe {
        let attrs: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> =
            NSDictionary::from_slices(&[NSFontAttributeName], &[font as &AnyObject]);
        NSString::from_str(text)
            .sizeWithAttributes(Some(&attrs))
            .width
    }
}

/// What a sub-agent is doing; a finished one says so until its row goes away.
pub fn child_activity(child: &SubAgentInfo) -> Option<String> {
    let label = phase_label(child.phase, child.last_tool.as_deref(), child.awaiting, &[]);
    label.or(if child.phase == AgentPhase::Done {
        Some("Done".to_string())
    } else {
        None
    })
}

/// The status glyph of a sub-agent row.
pub fn child_status(child: &SubAgentInfo) -> Option<StatusKind> {
    match child.phase {
        AgentPhase::Working => Some(StatusKind::Working),
        AgentPhase::NeedsInput => Some(StatusKind::Attention),
        AgentPhase::Done => Some(StatusKind::Done),
        AgentPhase::Idle => None,
    }
}

/// One label made of coloured runs in `label_font`.
fn attributed(parts: &[(String, Rgba)], label_font: &NSFont) -> Retained<NSAttributedString> {
    let text = NSMutableAttributedString::new();
    for (run, color) in parts {
        let range = NSRange::new(text.length(), 0);
        text.replaceCharactersInRange_withString(range, &NSString::from_str(run));
        let run = NSRange::new(range.location, text.length() - range.location);
        let color = color.ns();
        // SAFETY: an NSFont and an NSColor are the values these attribute names expect.
        unsafe {
            text.addAttribute_value_range(NSFontAttributeName, label_font, run);
            text.addAttribute_value_range(NSForegroundColorAttributeName, &color, run);
        }
    }
    Retained::into_super(text)
}

pub struct ChildIvars {
    tab_id: Cell<Option<TabId>>,
    /// Which nested row this cell shows.
    key: Cell<Option<RowKey>>,
    visual: Cell<RowVisual>,
    pill: Retained<CALayer>,
    glyph_text: Retained<NSTextField>,
    glyph_icon: Retained<NSImageView>,
    label: Retained<NSTextField>,
    /// The second line: the activity.
    detail: Retained<NSTextField>,
    /// The title's styled runs, before the cut to the label's current width.
    runs: RefCell<Vec<Run>>,
    /// The second line's runs.
    detail_runs: RefCell<Vec<Run>>,
    status: Retained<StatusView>,
}

define_class!(
    // SAFETY: NSView subclass without Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeChildCellView"]
    #[ivars = ChildIvars]
    pub struct ChildCellView;

    impl ChildCellView {
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.relayout();
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        /// The whole row is one target: clicks go to the table, which selects the parent.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            self.hit_test_impl(point)
        }
    }

    unsafe impl NSObjectProtocol for ChildCellView {}
);

impl ChildCellView {
    pub fn new(mtm: MainThreadMarker) -> Retained<ChildCellView> {
        let fonts = theme::fonts();
        let label = make_label(mtm, &fonts.title, NSLineBreakMode::ByTruncatingTail);
        let detail = make_label(mtm, &fonts.path, NSLineBreakMode::ByTruncatingTail);
        let glyph_text = make_label(mtm, &fonts.title, NSLineBreakMode::ByClipping);
        let ivars = ChildIvars {
            tab_id: Cell::new(None),
            key: Cell::new(None),
            visual: Cell::new(RowVisual::default()),
            pill: make_pill(),
            glyph_text,
            glyph_icon: make_glyph_icon(mtm),
            label,
            detail,
            runs: RefCell::new(Vec::new()),
            detail_runs: RefCell::new(Vec::new()),
            status: StatusView::new(mtm),
        };
        let this = mtm.alloc::<ChildCellView>().set_ivars(ivars);
        let frame = rect(
            0.0,
            0.0,
            theme::SIDEBAR_WIDTH,
            theme::ROW_HEIGHT + theme::ROW_GAP,
        );
        // SAFETY: NSView designated initialiser.
        let view: Retained<ChildCellView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.assemble();
        view.relayout();
        view
    }

    fn assemble(&self) {
        let ivars = self.ivars();
        self.setWantsLayer(true);
        if let Some(layer) = self.layer() {
            layer.addSublayer(&ivars.pill);
        }
        self.addSubview(&ivars.glyph_text);
        self.addSubview(&ivars.glyph_icon);
        self.addSubview(&ivars.label);
        self.addSubview(&ivars.detail);
        self.addSubview(&ivars.status);
    }

    fn hit_test_impl(&self, point: NSPoint) -> Option<Retained<NSView>> {
        // SAFETY: plain view-hierarchy query on the main thread.
        let parent = unsafe { self.superview() };
        let local = self.convertPoint_fromView(point, parent.as_deref());
        if NSPointInRect(local, self.bounds()) {
            return Some(Retained::into_super(self.retain()));
        }
        None
    }

    /// Positions from the pure layout: pill from `NEST_PILL_X`, glyph at 38, text at 58 and
    /// the status slot on the shared axis; the first line is centred 13 pt below the top. A
    /// sub-agent row is a 40 pt, two-line row like a spawned tab; `+N more` stays one line.
    fn relayout(&self) {
        let ivars = self.ivars();
        let width = self.bounds().size.width;
        let kind = ivars.key.get().map_or(RowKind::Child, RowKey::kind);
        let axes: Axes = layout::axes(kind, width);
        let pill_y = theme::ROW_GAP / 2.0;
        let height = layout::cell_height(kind) - theme::ROW_GAP;
        instant(|| {
            ivars.pill.setFrame(rect(
                axes.pill_x,
                pill_y,
                (width - axes.pill_x - theme::ROW_INSET_X).max(0.0),
                height,
            ));
        });
        let line_y = pill_y + height - theme::FIRST_LINE_CENTER - theme::TITLE_LINE / 2.0;
        let glyph = rect(axes.glyph_x, line_y, theme::GLYPH_SLOT, theme::TITLE_LINE);
        ivars.glyph_text.setFrame(glyph);
        ivars.glyph_icon.setFrame(glyph);
        let label_width = (axes.status_x - TITLE_TRAILING_GAP - axes.text_x).max(0.0);
        ivars
            .label
            .setFrame(rect(axes.text_x, line_y, label_width, theme::TITLE_LINE));
        let detail_y = pill_y + theme::ROW_TEXT_TOP;
        ivars
            .detail
            .setFrame(rect(axes.text_x, detail_y, label_width, theme::PATH_LINE));
        self.refresh_label();
        let slot_x = axes.status_center() - theme::TRAILING_SLOT / 2.0;
        ivars.status.setFrame(rect(
            slot_x,
            line_y,
            theme::TRAILING_SLOT,
            theme::TRAILING_SLOT,
        ));
    }

    /// Full configuration for a (re)used cell: the sub-agent at `key`, under `tab`.
    pub fn configure(&self, tab: &Tab, key: RowKey, visual: RowVisual) {
        let ivars = self.ivars();
        ivars.tab_id.set(Some(tab.id));
        ivars.key.set(Some(key));
        ivars.visual.set(visual);
        self.apply_content(tab, key);
        self.relayout();
        self.apply_visual(false);
    }

    /// Granular refresh (SPEC §7.1.3c): the sub-agent's content or look changed, its
    /// position did not.
    pub fn update(&self, tab: &Tab, visual: RowVisual) {
        let Some(key) = self.ivars().key.get() else {
            return;
        };
        self.apply_content(tab, key);
        self.refresh_label();
        self.set_visual(visual);
    }

    fn apply_content(&self, tab: &Tab, key: RowKey) {
        let ivars = self.ivars();
        let faint = theme::current().text_faint;
        let (runs, detail) = match key {
            RowKey::Child(_, index) => {
                let Some(child) = tab.agent.subagents.get(index) else {
                    return;
                };
                draw_mark(&ivars.glyph_text, &ivars.glyph_icon, tab.agent.kind, faint);
                ivars.status.set_kind(child_status(child));
                (child_title(child), child_detail(child))
            }
            RowKey::More(_) => {
                let (_, hidden) = layout::visible_children(tab);
                hide_mark(&ivars.glyph_text, &ivars.glyph_icon);
                ivars.status.set_kind(None);
                (vec![(format!("+{hidden} more"), faint)], Vec::new())
            }
            RowKey::Tab(_) => {
                hide_mark(&ivars.glyph_text, &ivars.glyph_icon);
                ivars.status.set_kind(None);
                (Vec::new(), Vec::new())
            }
        };
        ivars.runs.replace(runs);
        ivars.detail_runs.replace(detail);
    }

    /// The title cut to the label's current width (SPEC §3.9.4: tail-truncated as a whole).
    fn refresh_label(&self) {
        let ivars = self.ivars();
        let width = ivars.label.frame().size.width;
        let label = title_label(&ivars.runs.borrow(), width);
        ivars.label.setAttributedStringValue(&label);
        let detail_width = ivars.detail.frame().size.width;
        let detail = detail_label(&ivars.detail_runs.borrow(), detail_width);
        ivars.detail.setAttributedStringValue(&detail);
    }

    /// Hover/pressed follow the row; a nested row is never selected and shows no hint.
    pub fn set_visual(&self, visual: RowVisual) {
        if self.ivars().visual.replace(visual) == visual {
            return;
        }
        self.apply_visual(true);
    }

    /// Pill fill follows the visual state (rest is transparent, SPEC §3.9.4).
    fn apply_visual(&self, animate: bool) {
        let theme = theme::current();
        let color = self.ivars().visual.get().fill(&theme).cg();
        if animate {
            animated(theme::FADE_SECS, || {
                self.ivars().pill.setBackgroundColor(Some(&color))
            });
        } else {
            instant(|| self.ivars().pill.setBackgroundColor(Some(&color)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flaude_proto::Awaiting;

    fn child(kind: Option<&str>, phase: AgentPhase, tool: Option<&str>) -> SubAgentInfo {
        SubAgentInfo {
            id: "a1".into(),
            kind: kind.map(str::to_owned),
            phase,
            last_tool: tool.map(str::to_owned),
            awaiting: None,
            transcript: None,
        }
    }

    #[test]
    fn activity_follows_the_phase() {
        let working = child(Some("Explore"), AgentPhase::Working, Some("Grep"));
        assert_eq!(child_activity(&working).as_deref(), Some("Searching"));
        assert_eq!(child_status(&working), Some(StatusKind::Working));
        let thinking = child(Some("Plan"), AgentPhase::Working, None);
        assert_eq!(child_activity(&thinking).as_deref(), Some("Thinking"));
        let mut waiting = child(Some("Explore"), AgentPhase::NeedsInput, Some("Bash"));
        waiting.awaiting = Some(Awaiting::Permission);
        assert_eq!(
            child_activity(&waiting).as_deref(),
            Some("Permission: Bash")
        );
        let mut notified = child(Some("Explore"), AgentPhase::NeedsInput, None);
        notified.awaiting = Some(Awaiting::Notice);
        assert_eq!(
            child_activity(&notified).as_deref(),
            Some("Waiting for you")
        );
        assert_eq!(child_status(&waiting), Some(StatusKind::Attention));
        let done = child(Some("Explore"), AgentPhase::Done, Some("Grep"));
        assert_eq!(child_activity(&done).as_deref(), Some("Done"));
        assert_eq!(child_status(&done), Some(StatusKind::Done));
        let idle = child(None, AgentPhase::Idle, None);
        assert_eq!(child_activity(&idle), None);
        assert_eq!(child_status(&idle), None);
    }

    /// A measuring closure for the pure cut: 10 pt per character.
    fn monospace(text: &str) -> f64 {
        text.chars().count() as f64 * 10.0
    }

    fn title_text(child: &SubAgentInfo, width: f64) -> String {
        title_label(&child_title(child), width).string().to_string()
    }

    fn detail_text(child: &SubAgentInfo) -> String {
        detail_label(&child_detail(child), 1000.0)
            .string()
            .to_string()
    }

    fn parts(runs: &[Run]) -> Vec<(String, Rgba)> {
        runs.to_vec()
    }

    #[test]
    fn a_title_that_fits_is_left_alone() {
        let runs = vec![
            ("Explore".to_string(), Rgba::CLEAR),
            (" · Searching".to_string(), Rgba::CLEAR),
        ];
        assert_eq!(parts(&fit_runs(&runs, 190.0, monospace)), runs);
    }

    #[test]
    fn a_cut_title_keeps_whole_characters_and_ends_with_an_ellipsis() {
        let name = "general-purpose";
        let activity = " · Editing";
        let runs = vec![
            (name.to_string(), Rgba::CLEAR),
            (activity.to_string(), Rgba::new(1.0, 1.0, 1.0, 1.0)),
        ];
        // 19 characters fit before the ellipsis: the cut lands inside the activity
        let cut = fit_runs(&runs, 200.0, monospace);
        let joined: String = cut.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(joined, "general-purpose · E…");
        assert_eq!(cut[0].0, "general-purpose");
        assert_eq!(cut[1].0, " · E…");
    }

    #[test]
    fn a_cut_never_leaves_a_dangling_separator() {
        let runs = vec![
            ("Explore".to_string(), Rgba::CLEAR),
            (" · Searching".to_string(), Rgba::new(1.0, 1.0, 1.0, 1.0)),
        ];
        // The cut would land right after the separator: 8 characters fit
        let cut = fit_runs(&runs, 90.0, monospace);
        assert_eq!(cut.len(), 1);
        assert_eq!(cut[0].0, "Explore…");
        // A cut inside the name keeps only the name's run
        let cut = fit_runs(&runs, 50.0, monospace);
        assert_eq!(cut.len(), 1);
        assert_eq!(cut[0].0, "Expl…");
    }

    #[test]
    fn nothing_fits_in_a_narrow_label() {
        let runs = vec![("Explore".to_string(), Rgba::CLEAR)];
        assert!(fit_runs(&runs, 5.0, monospace).is_empty());
        // Only the ellipsis fits
        assert_eq!(fit_runs(&runs, 10.0, monospace)[0].0, "…");
    }

    #[test]
    fn the_real_font_cuts_a_long_title_with_an_ellipsis() {
        let long = child(Some("general-purpose"), AgentPhase::Working, Some("Edit"));
        let narrow = title_text(&long, 60.0);
        assert!(narrow.ends_with('…'), "{narrow}");
        assert_eq!(title_text(&long, 1000.0), "general-purpose");
        assert_eq!(detail_text(&long), "Editing");
    }

    #[test]
    fn the_first_line_is_the_type_and_the_second_the_activity() {
        let title = |c: &SubAgentInfo| title_text(c, 1000.0);
        let working = child(Some("Explore"), AgentPhase::Working, Some("Grep"));
        assert_eq!(title(&working), "Explore");
        assert_eq!(detail_text(&working), "Searching");
        // no type reported (Claude's internal agents): a neutral name
        let internal = child(None, AgentPhase::Done, None);
        assert_eq!(title(&internal), "Sub-agent");
        assert_eq!(detail_text(&internal), "Done");
        let idle = child(Some("  "), AgentPhase::Idle, None);
        assert_eq!(title(&idle), "Sub-agent");
        assert_eq!(detail_text(&idle), "");
    }
}
