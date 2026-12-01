//! The Activity panel window (SPEC §3.15.1–3.15.3): one reused floating utility panel,
//! 360 pt wide, laid out with the Settings window's tokens and fonts (`text.muted`
//! headings, the 20 pt left axis, no boxes or lines).
//!
//! Lifecycle: opening the panel creates the one-second refresh timer and takes an
//! immediate first sample; closing it (close button, Esc, ⌘W while key) invalidates the
//! timer, so **nothing samples while the panel is closed**. The tick also skips sampling
//! while the panel is hidden or occluded or the app is inactive (SPEC §3.15.2). Process
//! reads run on a background queue and post a typed [`Snapshot`] back to the main queue.

use super::sampler::Sampler;
use super::snapshot::{Snapshot, TabUsage};
use crate::controller::{
    self,
    platform::{defer, defer_after},
};
use crate::tabs::TabId;
use crate::theme;
use dispatch2::{DispatchQueue, DispatchQueueGlobalPriority, GlobalQueueIdentifier};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// The window title (also what `expect-window` looks for).
pub const TITLE: &str = "Activity";

/// Fixed panel width (SPEC §3.15.1).
pub const WIDTH: f64 = 360.0;

/// The left axis shared with the sidebar and Settings (SPEC §3.7.4 `ALIGN_X`).
const AXIS: f64 = theme::ALIGN_X;
const RIGHT: f64 = WIDTH - theme::ALIGN_X;
const TOP_PAD: f64 = 44.0;
const BOTTOM_PAD: f64 = 20.0;
const ROW_HEIGHT: f64 = 20.0;
const ROW_GAP: f64 = 2.0;
/// Air after the Flaude row and before the Total row.
const SECTION_GAP: f64 = 12.0;
const HEADING_HEIGHT: f64 = 16.0;
const HEADING_GAP: f64 = 6.0;
const LABEL_HEIGHT: f64 = 16.0;
/// Nested tabs indent, matching the sidebar's visual title offset (§3.15.2).
const NEST_INDENT: f64 = 18.0;
const TITLE_WIDTH: f64 = 120.0;
/// The "Flaude" row's title column: shorter than a tab's, so its threads column ends
/// before the CPU column instead of running into it.
const APP_TITLE_WIDTH: f64 = 100.0;
const CPU_WIDTH: f64 = 44.0;
const MEM_WIDTH: f64 = 64.0;
/// Right edge of the CPU column.
const CPU_RIGHT: f64 = 244.0;
/// Right edge of the memory column.
const MEM_RIGHT: f64 = RIGHT - 24.0;
/// One refresh per second (SPEC §3.15.2).
const REFRESH: f64 = 1.0;
/// The one extra sample shortly after opening: the first sample has no CPU baseline, so
/// without it the column shows em dashes for a whole second.
const QUICK_SAMPLE: Duration = Duration::from_millis(400);
/// Gap between a row's title and the CPU column; long titles truncate instead of running
/// into the numbers.
const TITLE_GAP: f64 = 8.0;
/// The em dash shown where a value could not be read (SPEC §3.15.2).
const DASH: &str = "—";

/// One tab row: what identifies it, and its three cells.
struct Row {
    key: RowKey,
    title: Retained<NSTextField>,
    cpu: Retained<NSTextField>,
    mem: Retained<NSTextField>,
}

/// The tab rows' identity, so rows are rebuilt only when they really change.
struct RowKey {
    id: TabId,
    depth: usize,
    title: String,
}

/// Every field of the panel. The tab rows are the only part that changes while the panel
/// exists, so they alone sit in a `RefCell` (callbacks reach the panel from several AppKit
/// paths, always through the shared `Rc`).
struct Fields {
    app_title: Retained<NSTextField>,
    app_threads: Retained<NSTextField>,
    app_cpu: Retained<NSTextField>,
    app_mem: Retained<NSTextField>,
    tabs_heading: Retained<NSTextField>,
    total_title: Retained<NSTextField>,
    total_cpu: Retained<NSTextField>,
    total_mem: Retained<NSTextField>,
    rows: RefCell<Vec<Row>>,
}

/// The panel singleton's state. `Rc`-shared with the theme observer; the mutable parts
/// live in `RefCell`s because callbacks reach it from several AppKit paths.
struct ActivityPanel {
    window: Retained<NSPanel>,
    content: Retained<ActivityContent>,
    fields: Fields,
    mediator: Retained<ActivityMediator>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    sampler: Arc<Sampler>,
}

thread_local! {
    static PANEL: RefCell<Option<Rc<ActivityPanel>>> = const { RefCell::new(None) };
}

/// The panel, cloned out of the thread-local (callers must not hold the borrow).
fn panel() -> Option<Rc<ActivityPanel>> {
    PANEL.with(|slot| slot.borrow().clone())
}

/// Open (and focus) the one Activity panel, creating it on first use. A repeated open
/// while it is visible just focuses it (SPEC §3.15.1: one panel, reused).
pub fn open() {
    if let Some(existing) = panel() {
        if !existing.window.isVisible() {
            start_sampling(&existing);
            refresh_rows(&existing);
        }
        show(&existing);
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let panel = Rc::new(build(mtm));
    observe_close(&panel);
    observe_main_window_close(&panel);
    PANEL.with(|slot| *slot.borrow_mut() = Some(panel.clone()));
    let weak = Rc::downgrade(&panel);
    theme::subscribe(move |_| {
        if let Some(panel) = weak.upgrade() {
            apply_theme(&panel);
        }
    });
    start_sampling(&panel);
    show(&panel);
}

/// Order the panel front and put the column on the responder chain, so Esc and ⌘W reach
/// the content's key handlers (the same arrangement as the Settings window).
fn show(panel: &Rc<ActivityPanel>) {
    panel.window.makeKeyAndOrderFront(None);
    panel.window.makeFirstResponder(Some(&panel.content));
}

/// Hide the panel and stop sampling (main window closing, app teardown).
pub fn close() {
    let Some(panel) = panel() else {
        return;
    };
    panel.window.orderOut(None);
    stop_sampling(&panel);
}

/// The timer tick (mediator): sample only when the panel is worth sampling for.
fn on_tick() {
    let Some(panel) = panel() else {
        return;
    };
    if should_sample(&panel) {
        sample_now(&panel);
    }
}

/// SPEC §3.15.2: nothing while the panel is closed, occluded, or the app is in the
/// background.
fn should_sample(panel: &ActivityPanel) -> bool {
    if !panel.window.isVisible() {
        return false;
    }
    // The driver runs without activating the app (FLAUDE_NO_ACTIVATE) and cannot control
    // which Space the user is on: while they work fullscreen elsewhere, the panel's
    // occlusion state reports it off-screen and the app never reports active. Sampling
    // then follows the panel's visibility alone, so the driven runs can assert the real
    // numbers. Release builds keep all three gates of SPEC §3.15.2.
    #[cfg(debug_assertions)]
    if crate::debug_input::is_driving() {
        return true;
    }
    if !panel
        .window
        .occlusionState()
        .contains(NSWindowOcclusionState::Visible)
    {
        return false;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    NSApplication::sharedApplication(mtm).isActive()
}

/// Gather the targets on the main thread, read them on a background queue, and apply the
/// snapshot on the main queue (SPEC §3.15.3).
fn sample_now(panel: &Rc<ActivityPanel>) {
    let app_pid = std::process::id() as i32;
    let tabs = tab_targets();
    let sampler = panel.sampler.clone();
    let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::Priority(
        DispatchQueueGlobalPriority::Low,
    ));
    queue.exec_async(move || {
        let snapshot = sampler.sample(app_pid, &tabs);
        defer(move || on_snapshot(snapshot));
    });
}

/// Apply a finished sample: remember it for the driver (debug), then update the rows.
fn on_snapshot(snapshot: Snapshot) {
    super::remember_snapshot(&snapshot);
    let Some(panel) = panel() else {
        return;
    };
    refresh_rows(&panel);
    apply_snapshot(&panel, &snapshot);
}

/// The app pid's and each tab's foreground pid, in sidebar order (main thread only: the
/// Ghostty surface calls are main-thread, SPEC §4.3.5a).
fn tab_targets() -> Vec<(TabId, i32)> {
    let Some(controller) = controller::controller() else {
        return Vec::new();
    };
    let order = controller.store.read(|store| store.order());
    order
        .into_iter()
        .map(|id| {
            let foreground = controller
                .runtime(id)
                .and_then(|runtime| runtime.handle())
                .and_then(|handle| handle.foreground_pid())
                .unwrap_or(0);
            (id, foreground)
        })
        .collect()
}

/// Create the repeating timer and take the first sample right away (SPEC §3.15.3: the
/// timer is created on open, cancelled on close).
fn start_sampling(panel: &Rc<ActivityPanel>) {
    if panel.timer.borrow().is_some() {
        return;
    }
    // The baselines of the previous open would turn the first sample into an average over
    // the whole time the panel was closed: start over, the quick sample below fills the column.
    panel.sampler.reset();
    // SAFETY: the selector is implemented by the mediator, which the panel (and then the
    // run loop's timer) keep alive; the timer repeats and is invalidated on close.
    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            REFRESH,
            &panel.mediator,
            sel!(tick:),
            None,
            true,
        )
    };
    let run_loop = NSRunLoop::mainRunLoop();
    // SAFETY: an extern constant from Foundation, valid for the process lifetime.
    let mode = unsafe { NSRunLoopCommonModes };
    // SAFETY: plain run-loop call with a live timer; common modes keep it firing during
    // menu tracking and scrolls.
    unsafe { run_loop.addTimer_forMode(&timer, mode) };
    *panel.timer.borrow_mut() = Some(timer);
    sample_now(panel);
    // One more sample soon after opening fills the CPU column; the repeating timer above
    // stays the only other source, so nothing samples while the panel is closed.
    defer_after(QUICK_SAMPLE, on_tick);
}

/// Invalidate the timer (if any) so nothing samples until the next open.
fn stop_sampling(panel: &ActivityPanel) {
    if let Some(timer) = panel.timer.borrow_mut().take() {
        timer.invalidate();
    }
}

// ---------------------------------------------------------------------------
// Building, laying out and filling the panel.
// ---------------------------------------------------------------------------

fn build(mtm: MainThreadMarker) -> ActivityPanel {
    let mediator = ActivityMediator::new(mtm);
    let window = build_window(mtm);
    let content = ActivityContent::new(mtm);
    set_identifier(&content, "activity.window");
    window.setContentView(Some(&content));
    let fields = build_fields(mtm, &content);
    let panel = ActivityPanel {
        window,
        content,
        fields,
        mediator,
        timer: RefCell::new(None),
        sampler: Sampler::new(),
    };
    layout(&panel);
    apply_theme(&panel);
    panel.window.center();
    panel
}

/// Titled, closable, floating utility panel; transparent titlebar over full-size content.
fn build_window(mtm: MainThreadMarker) -> Retained<NSPanel> {
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::UtilityWindow
        | NSWindowStyleMask::FullSizeContentView;
    let window = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        NSRect::ZERO,
        style,
        NSBackingStoreType::Buffered,
        false,
    );
    // SAFETY: required when a window is created outside a window controller.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitlebarAppearsTransparent(true);
    window.setTitle(&NSString::from_str(TITLE));
    window.setHidesOnDeactivate(false);
    window.setFloatingPanel(true);
    window
}

/// The static rows (Flaude, heading, Total) are built once; tab rows come and go.
fn build_fields(mtm: MainThreadMarker, content: &ActivityContent) -> Fields {
    let app_title = label(mtm, "Flaude");
    set_identifier(&app_title, "activity.app.title");
    let app_threads = label(mtm, "");
    app_threads.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    set_identifier(&app_threads, "activity.app.threads");
    let app_cpu = number(mtm);
    set_identifier(&app_cpu, "activity.app.cpu");
    let app_mem = number(mtm);
    set_identifier(&app_mem, "activity.app.mem");
    let tabs_heading = label(mtm, "Tabs");
    set_identifier(&tabs_heading, "activity.tabs");
    let total_title = label(mtm, "Total");
    set_identifier(&total_title, "activity.total.title");
    let total_cpu = number(mtm);
    set_identifier(&total_cpu, "activity.total.cpu");
    let total_mem = number(mtm);
    set_identifier(&total_mem, "activity.total.mem");
    let fields = Fields {
        app_title,
        app_threads,
        app_cpu,
        app_mem,
        tabs_heading,
        total_title,
        total_cpu,
        total_mem,
        rows: RefCell::new(Vec::new()),
    };
    for view in [
        &*fields.app_title,
        &*fields.app_threads,
        &*fields.app_cpu,
        &*fields.app_mem,
        &*fields.tabs_heading,
        &*fields.total_title,
        &*fields.total_cpu,
        &*fields.total_mem,
    ] {
        content.addSubview(view);
    }
    fields
}

fn label(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    field.setEditable(false);
    field.setSelectable(false);
    field.setBezeled(false);
    field.setDrawsBackground(false);
    field
}

/// A right-aligned number cell.
fn number(mtm: MainThreadMarker) -> Retained<NSTextField> {
    let field = label(mtm, "");
    field.setAlignment(NSTextAlignment::Right);
    field
}

fn set_identifier(view: &NSView, identifier: &str) {
    view.setIdentifier(Some(&NSString::from_str(identifier)));
}

fn place(field: &NSTextField, x: f64, top: f64, width: f64, height: f64) {
    field.setFrame(NSRect::new(
        NSPoint::new(x, top),
        NSSize::new(width, height),
    ));
}

/// What the rows should show now, from the store (main thread).
fn row_keys() -> Vec<RowKey> {
    let Some(controller) = controller::controller() else {
        return Vec::new();
    };
    let describe = |store: &crate::tabs::TabStore, id: TabId| {
        let tab = store.get(id).expect("order lists live tabs");
        let mut depth = 0;
        let mut parent = tab.parent;
        while let Some(current) = parent {
            depth += 1;
            parent = store.get(current).and_then(|ancestor| ancestor.parent);
        }
        RowKey {
            id,
            depth,
            title: tab.title().into_owned(),
        }
    };
    controller.store.read(|store| {
        store
            .order()
            .into_iter()
            .map(|id| describe(store, id))
            .collect()
    })
}

/// Rebuild the tab rows when their identity, order, depth or titles change; a plain
/// number refresh otherwise. Called on every snapshot and on reopen.
fn refresh_rows(panel: &Rc<ActivityPanel>) {
    let keys = row_keys();
    let same = {
        let rows = panel.fields.rows.borrow();
        rows.len() == keys.len()
            && rows.iter().zip(&keys).all(|(row, key)| {
                row.key.id == key.id && row.key.depth == key.depth && row.key.title == key.title
            })
    };
    if same {
        return;
    }
    for row in panel.fields.rows.borrow().iter() {
        row.title.removeFromSuperview();
        row.cpu.removeFromSuperview();
        row.mem.removeFromSuperview();
    }
    let mtm = panel.content.mtm();
    let mut rows = Vec::with_capacity(keys.len());
    for (index, key) in keys.into_iter().enumerate() {
        let title = label(mtm, &key.title);
        title.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        set_identifier(&title, &format!("activity.tab.{index}.title"));
        let cpu = number(mtm);
        set_identifier(&cpu, &format!("activity.tab.{index}.cpu"));
        let mem = number(mtm);
        set_identifier(&mem, &format!("activity.tab.{index}.mem"));
        panel.content.addSubview(&title);
        panel.content.addSubview(&cpu);
        panel.content.addSubview(&mem);
        rows.push(Row {
            key,
            title,
            cpu,
            mem,
        });
    }
    *panel.fields.rows.borrow_mut() = rows;
    layout(panel);
    apply_theme(panel);
}

/// The content height the current rows need.
fn content_height(fields: &Fields) -> f64 {
    let count = fields.rows.borrow().len();
    let tabs_block = if count == 0 {
        0.0
    } else {
        HEADING_HEIGHT + HEADING_GAP + count as f64 * (ROW_HEIGHT + ROW_GAP)
    };
    TOP_PAD + ROW_HEIGHT + SECTION_GAP + tabs_block + ROW_HEIGHT + BOTTOM_PAD
}

/// Place every field top-down (the content view is flipped) and size the window so its
/// top-left corner stays put.
fn layout(panel: &ActivityPanel) {
    let fields = &panel.fields;
    let mut top = layout_app_row(fields);
    top = layout_tab_rows(fields, top);
    layout_total_row(fields, top + SECTION_GAP - ROW_GAP);
    let height = content_height(fields);
    panel
        .content
        .setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, height)));
    resize_window(panel, height);
}

/// Place the Flaude row and return the top of the next block.
fn layout_app_row(fields: &Fields) -> f64 {
    let top = TOP_PAD;
    place(&fields.app_title, AXIS, top, TITLE_WIDTH, LABEL_HEIGHT);
    place(
        &fields.app_threads,
        AXIS + APP_TITLE_WIDTH,
        top,
        (CPU_RIGHT - CPU_WIDTH - TITLE_GAP - AXIS - APP_TITLE_WIDTH).max(0.0),
        LABEL_HEIGHT,
    );
    place(
        &fields.app_cpu,
        CPU_RIGHT - CPU_WIDTH,
        top,
        CPU_WIDTH,
        LABEL_HEIGHT,
    );
    place(
        &fields.app_mem,
        MEM_RIGHT - MEM_WIDTH,
        top,
        MEM_WIDTH,
        LABEL_HEIGHT,
    );
    TOP_PAD + ROW_HEIGHT + SECTION_GAP
}

/// Place the tab heading and every tab row (indented by depth) and return the top the
/// Total row starts from. The heading stays hidden when there are no tabs.
fn layout_tab_rows(fields: &Fields, start: f64) -> f64 {
    let mut top = start;
    let rows = fields.rows.borrow();
    let show_tabs = !rows.is_empty();
    fields.tabs_heading.setHidden(!show_tabs);
    if show_tabs {
        place(&fields.tabs_heading, AXIS, top, 200.0, HEADING_HEIGHT);
        top += HEADING_HEIGHT + HEADING_GAP;
    }
    for row in rows.iter() {
        top += ROW_GAP;
        place_row(row, top);
        top += ROW_HEIGHT;
    }
    top
}

/// Place one tab row's three fields, indented like the sidebar (SPEC §3.15.2).
fn place_row(row: &Row, top: f64) {
    let indent = NEST_INDENT * row.key.depth as f64;
    let left = AXIS + indent;
    let width = (CPU_RIGHT - CPU_WIDTH - TITLE_GAP - left).max(0.0);
    place(&row.title, left, top, width, LABEL_HEIGHT);
    place(
        &row.cpu,
        CPU_RIGHT - CPU_WIDTH,
        top,
        CPU_WIDTH,
        LABEL_HEIGHT,
    );
    place(
        &row.mem,
        MEM_RIGHT - MEM_WIDTH,
        top,
        MEM_WIDTH,
        LABEL_HEIGHT,
    );
}

/// Place the Total row's three fields.
fn layout_total_row(fields: &Fields, top: f64) {
    place(&fields.total_title, AXIS, top, TITLE_WIDTH, LABEL_HEIGHT);
    place(
        &fields.total_cpu,
        CPU_RIGHT - CPU_WIDTH,
        top,
        CPU_WIDTH,
        LABEL_HEIGHT,
    );
    place(
        &fields.total_mem,
        MEM_RIGHT - MEM_WIDTH,
        top,
        MEM_WIDTH,
        LABEL_HEIGHT,
    );
}

/// Keep the top-left corner fixed while the size follows the content (the width is
/// constant; the height follows the tab count). The first call turns the zero frame the
/// panel was created with into its real, on-screen size.
fn resize_window(panel: &ActivityPanel, height: f64) {
    let window = &panel.window;
    let frame = window.frame();
    let mut next = frame;
    next.size.width = WIDTH;
    next.size.height = height;
    next.origin.y = frame.origin.y + frame.size.height - height;
    window.setFrame_display(next, false);
}

/// Point the rows at one finished sample (numbers only; rows are rebuilt on identity
/// changes by [`refresh_rows`]).
fn apply_snapshot(panel: &ActivityPanel, snapshot: &Snapshot) {
    let fields = &panel.fields;
    set_number(&fields.app_cpu, snapshot.app.cpu_percent);
    set_memory(&fields.app_mem, snapshot.app.memory_bytes);
    let threads = snapshot
        .app
        .threads
        .map(|threads| format!("{threads} threads"))
        .unwrap_or_default();
    set_text(&fields.app_threads, &threads);
    let rows = fields.rows.borrow();
    for row in rows.iter() {
        // By id, not by position: tabs may have been added, closed or reordered while the
        // sample ran, and a neighbour's numbers must never land on this row.
        match tab_usage(snapshot, row.key.id) {
            Some(tab) if tab.readable => {
                set_number(&row.cpu, tab.usage.cpu_percent);
                set_memory(&row.mem, tab.usage.memory_bytes);
            }
            _ => {
                set_text(&row.cpu, DASH);
                set_text(&row.mem, DASH);
            }
        }
    }
    drop(rows);
    set_number(&fields.total_cpu, snapshot.total.cpu_percent);
    set_memory(&fields.total_mem, snapshot.total.memory_bytes);
}

/// The sampled usage of tab `id`, whatever position it had when the sample was taken.
fn tab_usage(snapshot: &Snapshot, id: TabId) -> Option<&TabUsage> {
    snapshot.tabs.iter().find(|tab| tab.id == id)
}

/// Percent of one core: one decimal below 10, integer above (Activity Monitor style).
fn format_percent(value: f64) -> String {
    if value < 10.0 {
        format!("{value:.1}%")
    } else {
        format!("{}%", value.round() as i64)
    }
}

/// Bytes as MB/GB (a terminal tree is never below a kilobyte in practice).
fn memory_text(bytes: Option<u64>) -> Option<String> {
    let bytes = bytes?;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * MB;
    let value = bytes as f64;
    if value >= GB {
        Some(format!("{:.2} GB", value / GB))
    } else if value >= 10.0 * MB {
        Some(format!("{:.0} MB", value / MB))
    } else {
        Some(format!("{:.1} MB", value / MB))
    }
}

fn set_number(field: &NSTextField, value: Option<f64>) {
    let text = value
        .map(format_percent)
        .unwrap_or_else(|| DASH.to_string());
    set_text(field, &text);
}

fn set_memory(field: &NSTextField, bytes: Option<u64>) {
    let text = memory_text(bytes).unwrap_or_else(|| DASH.to_string());
    set_text(field, &text);
}

fn set_text(field: &NSTextField, text: &str) {
    field.setStringValue(&NSString::from_str(text));
}

/// Colours and fonts follow the theme tokens; numbers get tabular figures.
fn apply_theme(panel: &ActivityPanel) {
    let theme = theme::current();
    let fonts = theme::fonts();
    panel
        .window
        .setBackgroundColor(Some(&theme.surface_terminal.ns()));
    panel.window.setOpaque(true);
    let name = if theme.dark {
        "NSAppearanceNameDarkAqua"
    } else {
        "NSAppearanceNameAqua"
    };
    let appearance = NSAppearance::appearanceNamed(&NSString::from_str(name));
    panel.window.setAppearance(appearance.as_deref());
    let numbers = tabular_variant(&fonts.title);
    for field in [
        &panel.fields.app_cpu,
        &panel.fields.app_mem,
        &panel.fields.total_cpu,
        &panel.fields.total_mem,
    ] {
        field.setFont(Some(&numbers));
        field.setTextColor(Some(&theme.text_normal.ns()));
    }
    for field in [&panel.fields.app_threads, &panel.fields.tabs_heading] {
        field.setFont(Some(&fonts.path));
        field.setTextColor(Some(&theme.text_muted.ns()));
    }
    for field in [&panel.fields.app_title, &panel.fields.total_title] {
        field.setFont(Some(&fonts.title));
        field.setTextColor(Some(&theme.text_strong.ns()));
    }
    for row in panel.fields.rows.borrow().iter() {
        row.title.setFont(Some(&fonts.title));
        row.title.setTextColor(Some(&theme.text_normal.ns()));
        row.cpu.setFont(Some(&numbers));
        row.cpu.setTextColor(Some(&theme.text_normal.ns()));
        row.mem.setFont(Some(&numbers));
        row.mem.setTextColor(Some(&theme.text_normal.ns()));
    }
}

/// The theme's title font with monospaced (tabular) digits, so the right-aligned columns
/// do not jitter between samples. Falls back to the plain font when the descriptor cannot
/// add the feature.
fn tabular_variant(font: &NSFont) -> Retained<NSFont> {
    // The values of CoreText's kCTFontFeatureTypeIdentifierKey /
    // kCTFontFeatureSelectorIdentifierKey: number spacing, monospaced digits.
    let type_key = NSString::from_str("CTFeatureTypeIdentifier");
    let selector_key = NSString::from_str("CTFeatureSelectorIdentifier");
    let feature_type = NSNumber::numberWithInt(objc2_core_text::kNumberSpacingType);
    let selector = i32::try_from(objc2_core_text::kMonospacedNumbersSelector).unwrap_or(0);
    let feature_selector = NSNumber::numberWithInt(selector);
    let feature = NSDictionary::from_slices(
        &[&*type_key, &*selector_key],
        &[&*feature_type, &*feature_selector],
    );
    let features = NSArray::from_slice(&[&*feature]);
    // The descriptor API takes its attribute values as plain objects.
    let features_object = Retained::<AnyObject>::from(features);
    // SAFETY: an extern constant from AppKit, valid for the process lifetime.
    let attribute = unsafe { objc2_app_kit::NSFontFeatureSettingsAttribute };
    let attributes = NSDictionary::from_slices(&[attribute], &[&*features_object]);
    // SAFETY: a documented AppKit query on descriptors this function owns; it cannot
    // move or free anything else.
    let modified = unsafe {
        font.fontDescriptor()
            .fontDescriptorByAddingAttributes(&attributes)
    };
    match NSFont::fontWithDescriptor_size(&modified, font.pointSize()) {
        Some(font) => font,
        None => font.retain(),
    }
}

// ---------------------------------------------------------------------------
// Observers and the Objective-C glue.
// ---------------------------------------------------------------------------

/// Stop sampling whenever the panel closes, whichever path closed it.
fn observe_close(panel: &Rc<ActivityPanel>) {
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: an extern constant from AppKit, valid to read for the process lifetime.
    let name = unsafe { NSWindowWillCloseNotification };
    // SAFETY: the mediator lives for the process (kept by the panel singleton) and
    // implements panelWillClose:.
    unsafe {
        center.addObserver_selector_name_object(
            &panel.mediator,
            sel!(panelWillClose:),
            Some(name),
            Some(&panel.window),
        )
    };
}

/// Close the panel when the main window closes, so the app cannot linger with only the
/// panel left (mirrors the Settings window).
fn observe_main_window_close(panel: &Rc<ActivityPanel>) {
    let Some(main) = controller::controller().map(|c| c.window.window.clone()) else {
        return;
    };
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: an extern constant from AppKit, valid to read for the process lifetime.
    let name = unsafe { NSWindowWillCloseNotification };
    // SAFETY: the mediator lives for the process and implements mainWindowWillClose:.
    unsafe {
        center.addObserver_selector_name_object(
            &panel.mediator,
            sel!(mainWindowWillClose:),
            Some(name),
            Some(&main),
        )
    };
}

pub struct ActivityContentIvars;

define_class!(
    // SAFETY: NSView subclass without Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeActivityContent"]
    #[ivars = ActivityContentIvars]
    pub struct ActivityContent;

    impl ActivityContent {
        /// Top-down layout: the panel positions everything in window points.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// ⌘W closes the panel, not the active tab (SPEC §3.15.1: closing stops sampling).
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: Option<&NSEvent>) -> Bool {
            if handle_key_equivalent(self, event) {
                return Bool::YES;
            }
            Bool::NO
        }

        /// Esc closes the panel too (plain Esc arrives as a keyDown, not an equivalent).
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: Option<&NSEvent>) {
            if handle_escape(self, event) {
                return;
            }
            // SAFETY: AppKit call with the event we were handed.
            unsafe { msg_send![super(self), keyDown: event] }
        }
    }

    unsafe impl NSObjectProtocol for ActivityContent {}
    unsafe impl NSUserInterfaceItemIdentification for ActivityContent {}
);

impl ActivityContent {
    fn new(mtm: MainThreadMarker) -> Retained<ActivityContent> {
        let this = mtm
            .alloc::<ActivityContent>()
            .set_ivars(ActivityContentIvars);
        // SAFETY: NSView designated initialiser.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

/// ⌘W (before the menu's tab-closing ⌘W sees it); mirrors the Settings window.
fn handle_key_equivalent(content: &ActivityContent, event: Option<&NSEvent>) -> bool {
    let Some(event) = event else {
        return false;
    };
    let flags = event.modifierFlags();
    let only_command = flags.contains(NSEventModifierFlags::Command)
        && !flags.intersects(
            NSEventModifierFlags::Shift
                | NSEventModifierFlags::Option
                | NSEventModifierFlags::Control,
        );
    let w = NSString::from_str("w");
    let pressed_w = event.charactersIgnoringModifiers() == Some(w);
    if only_command
        && pressed_w
        && let Some(window) = content.window()
    {
        window.performClose(None);
        return true;
    }
    false
}

fn handle_escape(content: &ActivityContent, event: Option<&NSEvent>) -> bool {
    let Some(event) = event else {
        return false;
    };
    let escape_key = NSString::from_str("\u{1b}");
    if event.characters() != Some(escape_key) {
        return false;
    }
    if let Some(window) = content.window() {
        window.performClose(None);
    }
    true
}

pub struct ActivityMediatorIvars;

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeActivityMediator"]
    #[ivars = ActivityMediatorIvars]
    pub struct ActivityMediator;

    impl ActivityMediator {
        /// The one-second refresh while the panel is open (SPEC §3.15.2).
        #[unsafe(method(tick:))]
        fn tick(&self, _timer: Option<&AnyObject>) {
            on_tick();
        }

        /// The panel is closing (close button, Esc, ⌘W, quit): stop sampling now, so no
        /// timer survives the closed panel.
        #[unsafe(method(panelWillClose:))]
        fn panel_will_close(&self, _notification: &NSNotification) {
            if let Some(panel) = panel() {
                stop_sampling(&panel);
            }
        }

        /// The main window is closing: hide the panel and stop sampling.
        #[unsafe(method(mainWindowWillClose:))]
        fn main_window_will_close(&self, _notification: &NSNotification) {
            close();
        }
    }

    unsafe impl NSObjectProtocol for ActivityMediator {}
);

impl ActivityMediator {
    fn new(mtm: MainThreadMarker) -> Retained<ActivityMediator> {
        let this = mtm
            .alloc::<ActivityMediator>()
            .set_ivars(ActivityMediatorIvars);
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

#[cfg(test)]
mod tests {
    use super::{Snapshot, TabUsage, tab_usage};
    use crate::activity::snapshot::Usage;
    use crate::tabs::TabId;

    #[test]
    fn a_row_takes_its_own_tab_whatever_the_sampled_order() {
        let first = TabId::new();
        let second = TabId::new();
        let snapshot = Snapshot {
            tabs: vec![
                TabUsage {
                    id: second,
                    readable: true,
                    usage: Usage {
                        cpu_percent: Some(5.0),
                        ..Usage::default()
                    },
                },
                TabUsage {
                    id: first,
                    readable: true,
                    usage: Usage {
                        cpu_percent: Some(9.0),
                        ..Usage::default()
                    },
                },
            ],
            ..Snapshot::default()
        };
        // the rows are in sidebar order [first, second]; the sample happened after a reorder
        assert_eq!(
            tab_usage(&snapshot, first).unwrap().usage.cpu_percent,
            Some(9.0)
        );
        assert_eq!(
            tab_usage(&snapshot, second).unwrap().usage.cpu_percent,
            Some(5.0)
        );
        // a tab opened while the sample ran has no numbers yet
        assert!(tab_usage(&snapshot, TabId::new()).is_none());
    }
}
