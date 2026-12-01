//! Tab row view (SPEC §3.4, §3.7.5b/c, §3.8): a soft pill with an agent mark, title and
//! subtitle, and a trailing slot that shows the status dot at rest, the close button on
//! hover, or a ⌘ number hint.
//!
//! The row owns no tab state: the sidebar controller passes in the `Tab` and a [`RowVisual`]
//! derived from the store, and the cell only draws them. Cells are reused by the table.

use super::marks;
use crate::status::TabStatus;
use crate::tabs::{AgentInfo, Fields, Tab, TabId};
use crate::theme::{self, Rgba};
use crate::widgets::{
    HoverFill, IconButton, IconSpec, StatusKind, StatusView, animated, instant, reduce_motion,
};
use flaude_ctl::jobs::state::JobState;
use flaude_proto::status::background_label;
use flaude_proto::{AgentKind, AgentPhase, Awaiting, BackgroundTask};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::*;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// Gap between the title and the trailing slot.
pub(super) const TITLE_TRAILING_GAP: f64 = 8.0;

/// `~`-abbreviate a path (SPEC §3.4.2).
pub fn abbreviate_home(path: &Path) -> String {
    let text = path.to_string_lossy();
    let Some(home) = std::env::var_os("HOME") else {
        return text.into_owned();
    };
    let home = home.to_string_lossy();
    if home.is_empty() {
        return text.into_owned();
    }
    if text == home {
        return "~".to_string();
    }
    match text.strip_prefix(&format!("{home}/")) {
        Some(rest) => format!("~/{rest}"),
        None => text.into_owned(),
    }
}

/// The shell prompt glyph (SPEC §3.8.2); every agent mark is a vector shape.
const SHELL_GLYPH: &str = "❯";
/// SF Symbol fallback for the shell glyph when the sidebar font lacks it.
const SHELL_SYMBOL: &str = "chevron.right";

/// The activity text for an agent phase (SPEC §3.8.3, §3.12.2), shared by tab rows and
/// sub-agent rows; `None` when nothing is running. A tab waiting on background work names
/// it (`Background: subagent`) instead of its last tool. Labels carry no targets: only the
/// tool name is shown, never a file name or command.
pub(super) fn phase_label(
    phase: AgentPhase,
    last_tool: Option<&str>,
    awaiting: Option<Awaiting>,
    background: &[BackgroundTask],
) -> Option<String> {
    match phase {
        AgentPhase::Working => Some(match background_label(background) {
            Some(label) => label,
            None => match last_tool.filter(|tool| !tool.is_empty()) {
                Some(tool) => activity_label(tool),
                None => "Thinking".to_string(),
            },
        }),
        AgentPhase::NeedsInput => Some(match awaiting {
            Some(Awaiting::Permission) => match last_tool.filter(|tool| !tool.is_empty()) {
                Some(tool) => format!("Permission: {tool}"),
                None => "Waiting for you".to_string(),
            },
            _ => "Waiting for you".to_string(),
        }),
        AgentPhase::Idle | AgentPhase::Done => None,
    }
}

/// The agent-driven subtitle, or `None` when the path should show (SPEC §3.8.3).
fn agent_subtitle(agent: &AgentInfo) -> Option<String> {
    phase_label(
        agent.phase,
        agent.last_tool.as_deref(),
        agent.awaiting,
        &agent.background,
    )
}

/// Tool name → activity label (SPEC §3.8.3).
pub(super) fn activity_label(tool: &str) -> String {
    match tool {
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => "Editing".to_string(),
        "Read" => "Reading".to_string(),
        "Bash" => "Running command".to_string(),
        "Grep" | "Glob" => "Searching".to_string(),
        "Task" => "Delegating".to_string(),
        "WebFetch" | "WebSearch" => "Browsing".to_string(),
        other => other.chars().take(24).collect(),
    }
}

/// The subtitle text and its truncation for `tab` (SPEC §3.8.3): agent activity while an
/// agent runs (tail-truncated), else the working directory (head-truncated, SPEC §3.4).
fn subtitle_parts(tab: &Tab) -> (String, NSLineBreakMode) {
    if theme::layout().agent_activity
        && let Some(label) = agent_subtitle(&tab.agent)
    {
        return (label, NSLineBreakMode::ByTruncatingTail);
    }
    (abbreviate_home(&tab.cwd), NSLineBreakMode::ByTruncatingHead)
}

/// Whether a root row earns a second line (SPEC §3.4.1): agent activity while an agent runs,
/// or a working directory whose folder name is not already the title. Everything else (a
/// plain shell sitting in the folder it is named after) is one calm line. Compact mode and a
/// hidden path always mean one line.
pub(super) fn has_second_line(tab: &Tab, layout: &theme::Layout) -> bool {
    if layout.single_line() {
        return false;
    }
    if layout.agent_activity && agent_subtitle(&tab.agent).is_some() {
        return true;
    }
    !folder_is_the_title(&tab.title(), &tab.cwd)
}

/// The title already names the folder, ignoring case: either the folder's own name or the
/// path as the second line would print it (`~/code/web`). The default title of a plain shell
/// is its abbreviated path, so that case has to count too.
fn folder_is_the_title(title: &str, cwd: &Path) -> bool {
    let title = title.trim();
    if title.eq_ignore_ascii_case(&abbreviate_home(cwd)) {
        return true;
    }
    match cwd.file_name() {
        Some(folder) => folder.to_string_lossy().eq_ignore_ascii_case(title),
        None => false,
    }
}

/// An SF Symbol image at the agent-mark point size, or `None` if the symbol is unknown.
pub(super) fn symbol_image(name: &str) -> Option<Retained<NSImage>> {
    symbol_image_sized(name, theme::ICON)
}

/// An SF Symbol image at `point_size`, or `None` if the symbol is unknown.
pub(super) fn symbol_image_sized(name: &str, point_size: f64) -> Option<Retained<NSImage>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        None,
    )?;
    // SAFETY: reading an AppKit weight constant.
    let weight = unsafe { NSFontWeightRegular };
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight_scale(
        point_size,
        weight,
        NSImageSymbolScale::Medium,
    );
    image.imageWithSymbolConfiguration(&config)
}

pub fn status_kind(tab: &Tab) -> Option<StatusKind> {
    if tab.exited.is_some() {
        return Some(StatusKind::Error);
    }
    if let Some(state) = tab.job_state {
        return Some(job_status_kind(state));
    }
    match tab.status {
        TabStatus::Idle => None,
        TabStatus::Working => Some(StatusKind::Working),
        TabStatus::NeedsInput => Some(StatusKind::Attention),
        TabStatus::Done => Some(StatusKind::Done),
        TabStatus::Bell => Some(StatusKind::Bell),
    }
}

/// The worker-job mark of SPEC §3.19.6: the working ring while the job runs (or is about
/// to: a pending job has a tab only because `spawn` is opening it), the finished mark when
/// it is done, the failed badge when it failed or was lost. The mark mirrors the folder,
/// so it stays after the user looks at the tab: the folder keeps saying `done`.
fn job_status_kind(state: JobState) -> StatusKind {
    match state {
        JobState::Pending | JobState::Running => StatusKind::Working,
        JobState::Done(_) => StatusKind::Done,
        JobState::Failed(_) | JobState::Lost => StatusKind::Attention,
    }
}

/// Everything about how a row looks that is not part of the tab itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowVisual {
    pub selected: bool,
    pub hover: bool,
    pub pressed: bool,
    pub window_key: bool,
    /// ⌘ is held: show this number (1–9) in the trailing slot.
    pub hint: Option<usize>,
}

impl RowVisual {
    /// Pressed beats selected beats hover (SPEC §3.7.5b); selection dims when the window is not key.
    pub(super) fn fill(&self, theme: &theme::Theme) -> Rgba {
        if self.pressed {
            return theme.fill_pressed;
        }
        if self.selected {
            return if self.window_key {
                theme.fill_selected
            } else {
                theme.fill_selected_inactive
            };
        }
        if self.hover {
            return theme.fill_hover;
        }
        Rgba::CLEAR
    }
}

pub(super) fn make_label(
    mtm: MainThreadMarker,
    font: &NSFont,
    mode: NSLineBreakMode,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    field.setFont(Some(font));
    field.setLineBreakMode(mode);
    field.setFocusRingType(NSFocusRingType::None);
    field
}

/// Draw the mark of `kind` in the glyph slot with `color` (SPEC §3.8.2): a vector mark
/// for a known agent, the `❯` text glyph (or its SF Symbol fallback) for a plain shell.
pub(super) fn draw_mark(
    glyph_text: &NSTextField,
    glyph_icon: &NSImageView,
    kind: AgentKind,
    color: Rgba,
) {
    let Some(image) = marks::image(kind, color, theme::MARK_SIZE, glyph_scale(glyph_icon)) else {
        draw_shell_mark(glyph_text, glyph_icon, color);
        return;
    };
    glyph_text.setHidden(true);
    glyph_text.setStringValue(&NSString::from_str(""));
    glyph_icon.setHidden(false);
    glyph_icon.setImage(Some(&image));
}

/// The backing scale of the view's window (2 on Retina), for device-pixel marks.
fn glyph_scale(view: &NSView) -> f64 {
    view.window()
        .map_or(2.0, |window| window.backingScaleFactor())
}

/// The shell's `❯` as text when the sidebar font has it, else as `chevron.right`.
fn draw_shell_mark(glyph_text: &NSTextField, glyph_icon: &NSImageView, color: Rgba) {
    if theme::font_renders(&theme::fonts().title, SHELL_GLYPH) {
        glyph_icon.setHidden(true);
        glyph_text.setHidden(false);
        glyph_text.setStringValue(&NSString::from_str(SHELL_GLYPH));
        glyph_text.setTextColor(Some(&color.ns()));
        return;
    }
    glyph_text.setHidden(true);
    glyph_text.setStringValue(&NSString::from_str(""));
    glyph_icon.setHidden(false);
    if let Some(image) = symbol_image(SHELL_SYMBOL) {
        glyph_icon.setImage(Some(&image));
    }
    glyph_icon.setContentTintColor(Some(&color.ns()));
}

/// Hide both mark views.
pub(super) fn hide_mark(glyph_text: &NSTextField, glyph_icon: &NSImageView) {
    glyph_text.setHidden(true);
    glyph_icon.setHidden(true);
}

/// The pin glyph of a pinned row (SPEC §3.17.2), in the close-button slot.
fn make_pin_icon(mtm: MainThreadMarker) -> Retained<NSImageView> {
    let view = make_glyph_icon(mtm);
    if let Some(image) = symbol_image_sized("pin.fill", theme::ICON_SMALL) {
        view.setImage(Some(&image));
    }
    view.setHidden(true);
    view
}

/// The image view that draws the agent mark (a vector image, or the shell glyph's SF Symbol
/// fallback, SPEC §3.8.2) and the pin glyph of a pinned row (SPEC §3.17.2).
pub(super) fn make_glyph_icon(mtm: MainThreadMarker) -> Retained<NSImageView> {
    let image_view = NSImageView::initWithFrame(
        NSImageView::alloc(mtm),
        rect(0.0, 0.0, theme::GLYPH_SLOT, theme::TITLE_LINE),
    );
    image_view.setImageScaling(NSImageScaling::ScaleNone);
    image_view.setImageAlignment(NSImageAlignment::AlignCenter);
    image_view.setHidden(true);
    image_view
}

fn make_close_button(
    mtm: MainThreadMarker,
    tab_id: Rc<Cell<Option<TabId>>>,
) -> Retained<IconButton> {
    let spec = IconSpec {
        symbol: "xmark",
        point_size: theme::ICON_SMALL,
        diameter: theme::TRAILING_SLOT,
        hover_fill: HoverFill::Pressed,
    };
    let close = IconButton::new(mtm, &spec, move || {
        if let Some(id) = tab_id.get() {
            crate::controller::ui_close_tab(id);
        }
    });
    close.setHidden(true);
    close
}

/// The rounded fill behind a nested row; a sublayer so colour changes can fade (SPEC §3.7.6).
pub(super) fn make_pill() -> Retained<CALayer> {
    let pill = CALayer::new();
    pill.setCornerRadius(theme::ROW_RADIUS);
    // SAFETY: reading a Core Animation constant.
    pill.setCornerCurve(unsafe { kCACornerCurveContinuous });
    pill.setBackgroundColor(Some(&Rgba::CLEAR.cg()));
    pill
}

/// The hover/selected fill: the only background a row has (SPEC §3.16.3b).
fn make_fill() -> Retained<CALayer> {
    let fill = CALayer::new();
    fill.setCornerRadius(theme::ROW_RADIUS);
    // SAFETY: reading a Core Animation constant.
    fill.setCornerCurve(unsafe { kCACornerCurveContinuous });
    fill.setBackgroundColor(Some(&Rgba::CLEAR.cg()));
    fill
}

/// The text-block frames `relayout` computes and `layout_text` applies.
struct TextAxes {
    glyph_x: f64,
    text_x: f64,
    slot_x: f64,
    title_y: f64,
    path_y: f64,
    title_width: f64,
    path_width: f64,
    single_line: bool,
}

pub struct CellIvars {
    tab_id: Rc<Cell<Option<TabId>>>,
    /// This row is a spawned tab (nested anatomy, 40 pt row), not a root row.
    nested: Cell<bool>,
    /// The tab is a pinned bookmark: the trailing slot shows a pin glyph (SPEC §3.17.2).
    pinned: Cell<bool>,
    /// A root row with nothing under its title: one line (SPEC §3.4.1), see [`has_second_line`].
    single: Cell<bool>,
    /// The tab's palette slot (SPEC §3.16).
    color: Cell<u8>,
    visual: Cell<RowVisual>,
    /// The hover/selected fill, over the tint.
    fill: Retained<CALayer>,
    /// The shell glyph in the fixed gutter (SPEC §3.8.2), as text when the sidebar font can
    /// draw it.
    glyph_text: Retained<NSTextField>,
    /// The agent mark: a vector image for a known agent, the SF Symbol fallback for the
    /// shell glyph.
    glyph_icon: Retained<NSImageView>,
    title: Retained<NSTextField>,
    /// The subtitle line: agent activity or the working directory (SPEC §3.8.3).
    path: Retained<NSTextField>,
    /// Shows the previous subtitle while a change cross-fades (SPEC §3.7.6).
    subtitle_ghost: Retained<NSTextField>,
    status: Retained<StatusView>,
    hint: Retained<NSTextField>,
    close: Retained<IconButton>,
    /// The pin glyph that replaces the status dot on a pinned row.
    pin: Retained<NSImageView>,
}

define_class!(
    // SAFETY: NSView subclass without Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeTabCellView"]
    #[ivars = CellIvars]
    pub struct TabCellView;

    impl TabCellView {
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.relayout();
        }

        /// Clicks go to the table (activation, drag), never to the labels.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        /// Only the close button is hit-tested individually; everything else is the row.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            self.hit_test_impl(point)
        }
    }

    unsafe impl NSObjectProtocol for TabCellView {}
);

impl TabCellView {
    pub fn new(mtm: MainThreadMarker) -> Retained<TabCellView> {
        let fonts = theme::fonts();
        let tab_id: Rc<Cell<Option<TabId>>> = Rc::new(Cell::new(None));
        let title = make_label(mtm, &fonts.title, NSLineBreakMode::ByTruncatingTail);
        let path = make_label(mtm, &fonts.path, NSLineBreakMode::ByTruncatingHead);
        let glyph_text = make_label(mtm, &fonts.title, NSLineBreakMode::ByClipping);
        let subtitle_ghost = make_label(mtm, &fonts.path, NSLineBreakMode::ByTruncatingHead);
        subtitle_ghost.setHidden(true);
        let glyph_icon = make_glyph_icon(mtm);
        let hint = make_label(mtm, &fonts.hint, NSLineBreakMode::ByClipping);
        hint.setAlignment(NSTextAlignment::Center);
        hint.setHidden(true);
        let ivars = CellIvars {
            tab_id: tab_id.clone(),
            nested: Cell::new(false),
            pinned: Cell::new(false),
            single: Cell::new(false),
            color: Cell::new(0),
            visual: Cell::new(RowVisual::default()),
            fill: make_fill(),
            glyph_text,
            glyph_icon,
            title,
            path,
            subtitle_ghost,
            status: StatusView::new(mtm),
            hint,
            close: make_close_button(mtm, tab_id),
            pin: make_pin_icon(mtm),
        };
        let this = mtm.alloc::<TabCellView>().set_ivars(ivars);
        let frame = rect(
            0.0,
            0.0,
            theme::SIDEBAR_WIDTH,
            theme::layout().cell_height(),
        );
        // SAFETY: NSView designated initialiser.
        let view: Retained<TabCellView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.assemble();
        view.relayout();
        view
    }

    fn hit_test_impl(&self, point: NSPoint) -> Option<Retained<NSView>> {
        // SAFETY: plain view-hierarchy query on the main thread.
        let parent = unsafe { self.superview() };
        let local = self.convertPoint_fromView(point, parent.as_deref());
        if !NSPointInRect(local, self.bounds()) {
            return None;
        }
        let close = &self.ivars().close;
        if !close.isHidden() && NSPointInRect(local, close.frame()) {
            return Some(Retained::into_super(close.clone()));
        }
        Some(Retained::into_super(self.retain()))
    }

    /// Add the pill layer and subviews.
    fn assemble(&self) {
        let ivars = self.ivars();
        self.setWantsLayer(true);
        if let Some(layer) = self.layer() {
            layer.addSublayer(&ivars.fill);
        }
        // Layer-backed so subtitle changes can cross-fade via their layers (SPEC §3.8.3).
        ivars.path.setWantsLayer(true);
        ivars.subtitle_ghost.setWantsLayer(true);
        self.addSubview(&ivars.glyph_text);
        self.addSubview(&ivars.glyph_icon);
        self.addSubview(&ivars.title);
        self.addSubview(&ivars.path);
        self.addSubview(&ivars.subtitle_ghost);
        ivars.status.place_on_mark();
        self.addSubview(&ivars.status);
        self.addSubview(&ivars.hint);
        self.addSubview(&ivars.close);
        self.addSubview(&ivars.pin);
    }

    fn relayout(&self) {
        let ivars = self.ivars();
        let width = self.bounds().size.width;
        let nested = ivars.nested.get();
        let single = !nested && ivars.single.get();
        let kind = if nested {
            super::layout::RowKind::Spawned
        } else if single {
            super::layout::RowKind::Line
        } else {
            super::layout::RowKind::Tab
        };
        // Every horizontal axis comes from the pure layout (SPEC §3.9.4, §3.9.5).
        let axes = super::layout::axes(kind, width);
        let pill_x = axes.pill_x;
        let pill_y = theme::ROW_GAP / 2.0;
        let pill_width = (width - pill_x - theme::ROW_INSET_X).max(0.0);
        // A spawned tab keeps its 40 pt two-line row even in compact mode (SPEC §3.9.5); a
        // root row is one line unless its second line says something (SPEC §3.4.1).
        let row_height = if single {
            theme::ROW_HEIGHT_COMPACT
        } else {
            theme::ROW_HEIGHT
        };
        let pill_frame = rect(pill_x, pill_y, pill_width, row_height);
        instant(|| {
            ivars.fill.setFrame(pill_frame);
        });
        // Title and subtitle share one left edge across all rows (SPEC §3.8.2).
        let title_width = (axes.status_x - TITLE_TRAILING_GAP - axes.text_x).max(0.0);
        let path_width = (pill_x + pill_width - theme::ROW_PAD_X - axes.text_x).max(0.0);
        let single_line = single;
        let (title_y, path_y) = if single_line {
            let centered = pill_y + (row_height - theme::TITLE_LINE) / 2.0;
            (centered, pill_y)
        } else {
            let path_y = pill_y + theme::ROW_TEXT_TOP;
            (path_y + theme::PATH_LINE, path_y)
        };
        let text = TextAxes {
            glyph_x: axes.glyph_x,
            text_x: axes.text_x,
            slot_x: axes.status_x,
            title_y,
            path_y,
            title_width,
            path_width,
            single_line,
        };
        self.layout_text(ivars, &text);
        ivars.hint.setFrame(rect(
            text.slot_x,
            text.title_y,
            theme::TRAILING_SLOT,
            theme::TITLE_LINE,
        ));
        self.layout_trailing_controls(ivars, text.slot_x, text.title_y);
    }

    /// The title, the path, the ghost and the state glyph share one text block.
    fn layout_text(&self, ivars: &CellIvars, text: &TextAxes) {
        ivars.title.setFrame(rect(
            text.text_x,
            text.title_y,
            text.title_width,
            theme::TITLE_LINE,
        ));
        ivars.path.setFrame(rect(
            text.text_x,
            text.path_y,
            text.path_width,
            theme::PATH_LINE,
        ));
        ivars.subtitle_ghost.setFrame(rect(
            text.text_x,
            text.path_y,
            text.path_width,
            theme::PATH_LINE,
        ));
        let glyph = rect(
            text.glyph_x,
            text.title_y,
            theme::GLYPH_SLOT,
            theme::TITLE_LINE,
        );
        ivars.glyph_text.setFrame(glyph);
        ivars.glyph_icon.setFrame(glyph);
        // The status ring and badge sit on the mark, centred on its slot (SPEC §3.7.5d).
        let ring = theme::MARK_RING;
        ivars.status.setFrame(rect(
            glyph.origin.x + (theme::GLYPH_SLOT - ring) / 2.0,
            glyph.origin.y + (theme::TITLE_LINE - ring) / 2.0,
            ring,
            ring,
        ));
        ivars.path.setHidden(text.single_line);
        ivars.subtitle_ghost.setHidden(text.single_line);
    }

    /// The close button and the pin glyph share one centred slot.
    fn layout_trailing_controls(&self, ivars: &CellIvars, slot_x: f64, title_y: f64) {
        let centred = rect(
            slot_x,
            title_y + (theme::TITLE_LINE - theme::TRAILING_SLOT) / 2.0,
            theme::TRAILING_SLOT,
            theme::TRAILING_SLOT,
        );
        ivars.close.setFrame(centred);
        ivars.pin.setFrame(centred);
    }

    /// Full configuration for a (re)used cell.
    pub fn configure(&self, tab: &Tab, visual: RowVisual) {
        let ivars = self.ivars();
        // A cell reused for another tab while that one was being renamed would keep an
        // editable title, the delegate and the pressed background (and never show its close
        // button): the old edit ends here.
        if ivars.tab_id.get() != Some(tab.id) && ivars.title.isEditable() {
            self.end_edit();
        }
        ivars.tab_id.set(Some(tab.id));
        ivars.nested.set(tab.parent.is_some());
        ivars.pinned.set(tab.pinned);
        ivars.single.set(!has_second_line(tab, &theme::layout()));
        ivars.color.set(tab.color.slot);
        ivars.visual.set(visual);
        self.apply_fonts();
        self.apply_title(tab, visual.selected);
        self.apply_glyph(tab);
        self.apply_subtitle(tab, false);
        self.apply_status(tab);
        self.apply_colour(tab);
        self.apply_visual(false);
    }

    /// Fonts follow the theme (a Ghostty `font-family` change): a reused or refreshed cell
    /// takes the current ones, not those of its creation.
    fn apply_fonts(&self) {
        let fonts = theme::fonts();
        let ivars = self.ivars();
        ivars.title.setFont(Some(&fonts.title));
        ivars.path.setFont(Some(&fonts.path));
        ivars.subtitle_ghost.setFont(Some(&fonts.path));
        ivars.glyph_text.setFont(Some(&fonts.title));
        ivars.hint.setFont(Some(&fonts.hint));
    }

    /// Whether `field` is this cell's title field (a rename's `controlTextDidEndEditing:`
    /// names the field whose editing ended).
    pub fn owns_title_field(&self, field: &NSTextField) -> bool {
        std::ptr::eq(&*self.ivars().title as *const NSTextField, field)
    }

    /// Granular refresh: only the parts named by `fields` (SPEC §7.1.3c). While the title is
    /// being renamed everything but the title text follows the store.
    pub fn update(&self, tab: &Tab, fields: Fields) {
        if fields.contains(Fields::PARENT) {
            // A promoted or detached tab changes anatomy (root or nested row).
            self.configure(tab, self.ivars().visual.get());
            return;
        }
        if fields.contains(Fields::TITLE) {
            self.apply_title(tab, self.ivars().visual.get().selected);
        }
        self.refit_lines(tab, fields);
        if fields.contains(Fields::AGENT) {
            self.apply_glyph(tab);
        }
        if fields.contains(Fields::AGENT) || fields.contains(Fields::CWD) {
            self.apply_subtitle(tab, true);
        }
        if fields.contains(Fields::STATUS) || fields.contains(Fields::EXITED) {
            self.apply_status(tab);
        }
        if fields.contains(Fields::COLOR) {
            self.apply_colour(tab);
        }
        if fields.contains(Fields::PIN) {
            self.ivars().pinned.set(tab.pinned);
            self.apply_visual(false);
        }
    }

    /// Whether the row still earns a second line after `fields` changed (SPEC §3.4.1): the title,
    /// the working directory, the agent and its status decide it. The table learns the new
    /// height from the sidebar state; the row just lays itself out again.
    fn refit_lines(&self, tab: &Tab, fields: Fields) {
        let relevant = Fields::TITLE | Fields::CWD | Fields::AGENT | Fields::STATUS;
        if !fields.intersects(relevant) || self.ivars().nested.get() {
            return;
        }
        let single = !has_second_line(tab, &theme::layout());
        if self.ivars().single.replace(single) != single {
            self.relayout();
        }
    }

    /// Change selection/hover/pressed/key/hint without touching the text.
    pub fn set_visual(&self, visual: RowVisual, tab: &Tab) {
        let previous = self.ivars().visual.replace(visual);
        if previous == visual {
            return;
        }
        if previous.selected != visual.selected {
            self.apply_title(tab, visual.selected);
        }
        self.apply_visual(true);
    }

    /// The resolved title (SPEC §3.8.1); colour carries the selection state. While the
    /// title is being renamed the field holds the user's text: only the colour follows.
    fn apply_title(&self, tab: &Tab, selected: bool) {
        let ivars = self.ivars();
        let theme = theme::current();
        let title_color = if selected {
            theme.text_strong
        } else {
            theme.text_normal
        };
        if !ivars.title.isEditable() {
            ivars
                .title
                .setStringValue(&NSString::from_str(&tab.title()));
        }
        ivars.title.setTextColor(Some(&title_color.ns()));
    }

    /// The agent mark in the fixed gutter (SPEC §3.8.2): a vector mark for a known agent,
    /// the shell glyph otherwise. The mark carries the tab's colour (SPEC §3.16.3) while
    /// `sidebar.tab_colors` is on; with it off agents are muted and plain shells faint.
    fn apply_glyph(&self, tab: &Tab) {
        let theme = theme::current();
        let color = if theme::layout().tab_colors {
            theme.tab_hue(self.ivars().color.get())
        } else if tab.agent.kind == AgentKind::Shell {
            theme.text_faint
        } else {
            theme.text_muted
        };
        let ivars = self.ivars();
        draw_mark(&ivars.glyph_text, &ivars.glyph_icon, tab.agent.kind, color);
    }

    /// The subtitle (SPEC §3.8.3): agent activity while an agent runs, else the path.
    /// Text changes cross-fade over `STATUS_FADE_SECS` unless Reduce Motion is on.
    fn apply_subtitle(&self, tab: &Tab, animate: bool) {
        let (text, mode) = subtitle_parts(tab);
        let ivars = self.ivars();
        let field = &ivars.path;
        let previous = field.stringValue().to_string();
        if previous == text && field.lineBreakMode() == mode {
            return;
        }
        let can_fade = animate && !reduce_motion() && !previous.is_empty() && !text.is_empty();
        if !can_fade {
            instant(|| {
                field.setLineBreakMode(mode);
                field.setStringValue(&NSString::from_str(&text));
                field.setTextColor(Some(&theme::current().text_muted.ns()));
                field.setAlphaValue(1.0);
                ivars.subtitle_ghost.setHidden(true);
                ivars.subtitle_ghost.setAlphaValue(0.0);
            });
            return;
        }
        ivars.subtitle_ghost.setHidden(false);
        ivars
            .subtitle_ghost
            .setStringValue(&NSString::from_str(&previous));
        ivars.subtitle_ghost.setAlphaValue(1.0);
        ivars.subtitle_ghost.setLineBreakMode(field.lineBreakMode());
        instant(|| {
            field.setLineBreakMode(mode);
            field.setStringValue(&NSString::from_str(&text));
            field.setTextColor(Some(&theme::current().text_muted.ns()));
            field.setAlphaValue(0.0);
        });
        animated(theme::STATUS_FADE_SECS, || {
            ivars.subtitle_ghost.setAlphaValue(0.0);
            field.setAlphaValue(1.0);
        });
    }

    fn apply_status(&self, tab: &Tab) {
        self.ivars().status.set_kind(status_kind(tab));
    }

    /// The tab colour lives in the mark (SPEC §3.16.3): a colour change redraws it. There is
    /// no tint under the row and no edge bar any more.
    fn apply_colour(&self, tab: &Tab) {
        self.apply_glyph(tab);
    }

    fn apply_visual(&self, animate: bool) {
        let ivars = self.ivars();
        let theme = theme::current();
        let visual = ivars.visual.get();
        let color = visual.fill(&theme).cg();
        if animate {
            animated(theme::FADE_SECS, || {
                ivars.fill.setBackgroundColor(Some(&color))
            });
        } else {
            instant(|| ivars.fill.setBackgroundColor(Some(&color)));
        }
        self.apply_trailing(visual, &theme);
    }

    /// Hint beats close beats the pin glyph in the trailing slot (SPEC §3.7.5c, §3.17.2); the
    /// status lives on the mark and is always visible.
    fn apply_trailing(&self, visual: RowVisual, theme: &theme::Theme) {
        let ivars = self.ivars();
        let showing_hint = visual.hint.is_some();
        if let Some(number) = visual.hint {
            ivars
                .hint
                .setStringValue(&NSString::from_str(&number.to_string()));
            ivars.hint.setTextColor(Some(&theme.text_faint.ns()));
        }
        let editing = ivars.title.isEditable();
        let showing_close = visual.hover && !showing_hint && !editing;
        let showing_pin = ivars.pinned.get() && !showing_hint && !showing_close;
        ivars.hint.setHidden(!showing_hint);
        ivars.close.setHidden(!showing_close);
        ivars.pin.setHidden(!showing_pin);
        if showing_pin {
            ivars.pin.setContentTintColor(Some(&theme.text_muted.ns()));
        }
        if !showing_close {
            ivars.close.reset_interaction();
        }
    }

    /// Start inline rename of the title in place (SPEC §3.7.5g).
    pub fn begin_edit(
        &self,
        delegate: &ProtocolObject<dyn NSTextFieldDelegate>,
        window: Option<&NSWindow>,
    ) {
        let field = &self.ivars().title;
        field.setEditable(true);
        field.setSelectable(true);
        field.setBordered(false);
        field.setDrawsBackground(true);
        field.setBackgroundColor(Some(&theme::current().fill_pressed.ns()));
        // SAFETY: the delegate (sidebar controller) lives for the whole process.
        unsafe { field.setDelegate(Some(delegate)) };
        if let Some(window) = window {
            // Real events showed that `selectText:` after this point ends the editing
            // session at once (controlTextDidEndEditing fires during the call, the commit
            // runs with the unchanged text and the field editor is re-asserted over the
            // terminal focus). Becoming first responder is enough: a fresh field editor
            // selects the whole title anyway.
            window.makeFirstResponder(Some(field));
        }
        self.apply_visual(false);
    }

    pub fn end_edit(&self) {
        let field = &self.ivars().title;
        field.setEditable(false);
        field.setSelectable(false);
        field.setDrawsBackground(false);
        // SAFETY: clearing the delegate.
        unsafe { field.setDelegate(None) };
        self.apply_visual(false);
    }

    /// Whether the title field is in its rename (editing) state.
    #[cfg(debug_assertions)]
    pub fn is_editing(&self) -> bool {
        self.ivars().title.isEditable()
    }

    /// Edited title text.
    pub fn edited_text(&self) -> String {
        self.ivars().title.stringValue().to_string()
    }

    /// The title field's frame in the cell's coordinates (input driver, `click-title`).
    #[cfg(debug_assertions)]
    pub fn title_frame(&self) -> NSRect {
        self.ivars().title.frame()
    }

    /// Whether the close button is showing (input driver hover assertion).
    #[cfg(debug_assertions)]
    pub fn close_visible(&self) -> bool {
        !self.ivars().close.isHidden()
    }
}

#[cfg(test)]
mod tests;
