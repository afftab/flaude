//! Main window: one continuous surface, `NSWindow` + `NSSplitView` (sidebar | terminals),
//! floating exit banner and link preview (SPEC §3.1–3.2, §3.7).

mod collapse;
mod find;
mod header;
mod pill;
mod saved;
mod split;
mod traffic;
pub mod viewer;

use crate::sidebar::Sidebar;
use crate::tabs::SharedStore;
use crate::terminal_view::TerminalView;
use crate::theme;
use collapse::CollapsePhase;
use find::FindPill;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use pill::Pill;
use split::FlaudeSplitView;
use std::cell::Cell;
use std::rc::Rc;

const WINDOW_SIZE: (f64, f64) = (1100.0, 720.0);
const MIN_WINDOW_SIZE: (f64, f64) = (640.0, 400.0);
/// Share of the terminal column a link preview may use.
const LINK_MAX_WIDTH_SHARE: f64 = 0.6;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn resize_all() -> NSAutoresizingMaskOptions {
    NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable
}

pub struct MainWindow {
    pub window: Retained<NSWindow>,
    pub split: Retained<FlaudeSplitView>,
    pub sidebar: Rc<Sidebar>,
    /// Bumped by every sidebar toggle; an animation whose number is no longer current was
    /// superseded and its completion must not touch the split view (SPEC §3.7.6).
    pub(crate) collapse_generation: Cell<u64>,
    /// The sidebar animation under way, if any.
    pub(crate) collapse_phase: Cell<CollapsePhase>,
    /// Holds every tab's `TerminalView` (only the active one is visible).
    pub terminals: Retained<NSView>,
    banner: Pill,
    link: Pill,
    notice: Pill,
    find: FindPill,
    /// The sub-agent viewer, the split view's third pane while open (SPEC §3.18).
    pub viewer: viewer::ViewerPanel,
    /// The width the viewer last had, restored the next time it opens.
    viewer_width: Cell<f64>,
    /// The active tab's title in the 44 pt header row (SPEC §3.2.5).
    header_title: header::HeaderTitle,
    saved_sidebar_width: Cell<f64>,
    /// Space above the terminal views so the first terminal line lines up with the first tab row.
    terminal_top: Cell<f64>,
    terminal_padding_y: Cell<f64>,
    terminal_line_height: Cell<f64>,
    /// Keeps the title-bar button observers alive.
    _traffic_observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

/// Borderless-looking window: transparent title bar over full-size content (SPEC §3.7.1a).
fn build_window(
    mtm: MainThreadMarker,
    delegate: &ProtocolObject<dyn NSWindowDelegate>,
) -> Retained<NSWindow> {
    let (width, height) = WINDOW_SIZE;
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView;
    // SAFETY: standard NSWindow initialiser on the main thread.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect(0.0, 0.0, width, height),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: required when a window is created outside a window controller.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitlebarAppearsTransparent(true);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    // The title itself follows the active tab, so the input driver addresses this window
    // by identifier instead (`activate` without a title).
    window.setIdentifier(Some(&NSString::from_str("main.window")));
    window.setTitle(&NSString::from_str("Flaude"));
    window.setMinSize(NSSize::new(MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1));
    window.setDelegate(Some(delegate));
    // Sidebar hover (SPEC §3.7.7) needs `mouseMoved:` while the pointer travels between
    // rows. Windows drop mouse-moved events unless this is on, so the tracking area would
    // only ever see enter/exit — hover would freeze on the row first entered.
    window.setAcceptsMouseMovedEvents(true);
    window.center();
    window
}

/// The floating pills over the terminal column (SPEC §3.7.5f): the exit banner
/// (bottom-centre, text-only actions), the link preview (bottom-left), the config notice
/// (top-centre) and the find pill (top-right).
fn build_pills(
    mtm: MainThreadMarker,
    terminals: &NSView,
    action_target: &AnyObject,
) -> (Pill, Pill, Pill, FindPill) {
    let actions = [
        ("⏎ Restart", objc2::sel!(restartTab:)),
        ("⌘W Close", objc2::sel!(closeTab:)),
    ];
    let banner = Pill::new(mtm, true, &actions, Some(action_target));
    let centered =
        NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMaxXMargin;
    banner.view.setAutoresizingMask(centered);
    terminals.addSubview(&banner.view);
    let link = Pill::new(mtm, false, &[], None);
    link.view
        .setAutoresizingMask(NSAutoresizingMaskOptions::ViewMaxXMargin);
    terminals.addSubview(&link.view);
    let notice = Pill::new(mtm, true, &[], None);
    let top_center = NSAutoresizingMaskOptions::ViewMinXMargin
        | NSAutoresizingMaskOptions::ViewMaxXMargin
        | NSAutoresizingMaskOptions::ViewMinYMargin;
    notice.view.setAutoresizingMask(top_center);
    terminals.addSubview(&notice.view);
    let find = FindPill::new(mtm);
    let top_right =
        NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMinYMargin;
    find.view.setAutoresizingMask(top_right);
    terminals.addSubview(&find.view);
    (banner, link, notice, find)
}

impl MainWindow {
    pub fn new(
        mtm: MainThreadMarker,
        store: Rc<SharedStore>,
        delegate: &ProtocolObject<dyn NSWindowDelegate>,
        split_delegate: &ProtocolObject<dyn NSSplitViewDelegate>,
        action_target: &AnyObject,
    ) -> Rc<MainWindow> {
        let (width, height) = WINDOW_SIZE;
        let window = build_window(mtm, delegate);
        let split = FlaudeSplitView::new(mtm, NSSize::new(width, height));
        split.setVertical(true);
        split.setDividerStyle(NSSplitViewDividerStyle::Thin);
        split.setDelegate(Some(split_delegate));
        split.setAutoresizingMask(resize_all());

        let sidebar = Sidebar::new(mtm, store, rect(0.0, 0.0, theme::SIDEBAR_WIDTH, height));
        let terminal_frame = rect(0.0, 0.0, width - theme::SIDEBAR_WIDTH, height);
        let terminals = NSView::initWithFrame(NSView::alloc(mtm), terminal_frame);
        terminals.setAutoresizingMask(resize_all());
        split.addSubview(&sidebar.view);
        split.addSubview(&terminals);
        let viewer = viewer::ViewerPanel::new(mtm, crate::controller::ui_close_viewer);
        split.addSubview(&viewer.view);
        window.setContentView(Some(&split));
        split.setPosition_ofDividerAtIndex(theme::SIDEBAR_WIDTH, 0);

        let (banner, link, notice, find) = build_pills(mtm, &terminals, action_target);

        let header_title = header::HeaderTitle::new(mtm);
        // Under the floating pills, so a notice or banner draws over it when both show.
        terminals.addSubview_positioned_relativeTo(
            header_title.view(),
            NSWindowOrderingMode::Below,
            Some(&banner.view),
        );
        header_title.layout(&terminals, true);
        header_title.apply_theme();

        let traffic_observers = traffic::keep_aligned(&window);
        let main_window = Rc::new(MainWindow {
            window,
            split,
            sidebar,
            collapse_generation: Cell::new(0),
            collapse_phase: Cell::new(CollapsePhase::Stable),
            terminals,
            banner,
            link,
            notice,
            find,
            viewer,
            viewer_width: Cell::new(viewer::DEFAULT_WIDTH),
            header_title,
            saved_sidebar_width: Cell::new(theme::SIDEBAR_WIDTH),
            terminal_top: Cell::new(theme::CONTENT_TOP),
            terminal_padding_y: Cell::new(0.0),
            terminal_line_height: Cell::new(theme::TITLE_LINE),
            _traffic_observers: traffic_observers,
        });
        main_window.apply_theme();
        main_window.layout_traffic_lights();
        main_window
    }

    /// Whether the sub-agent panel is open (SPEC §3.18).
    pub fn viewer_visible(&self) -> bool {
        !self.viewer.view.isHidden()
    }

    /// The panel's width now, 0 while it is closed.
    pub(crate) fn viewer_width_now(&self) -> f64 {
        if self.viewer_visible() {
            self.viewer.view.frame().size.width
        } else {
            0.0
        }
    }

    /// Open the panel at its last width: the terminal column gives up the room, but never goes
    /// below its minimum (SPEC §3.18).
    pub fn show_viewer(&self) {
        if self.viewer_visible() {
            return;
        }
        let total = self.split.bounds().size.width;
        let sidebar = if self.sidebar_collapsed() {
            0.0
        } else {
            self.sidebar.view.frame().size.width
        };
        let room = (total - sidebar - viewer::MIN_TERMINAL_WIDTH).max(viewer::MIN_WIDTH);
        let width = self.viewer_width.get().clamp(viewer::MIN_WIDTH, room);
        self.viewer.view.setHidden(false);
        self.split.adjustSubviews();
        self.split.setPosition_ofDividerAtIndex(total - width, 1);
        self.viewer.layout();
        self.relayout_header_title();
    }

    /// Close the panel and give the terminal its width back; the panel's width is remembered.
    pub fn hide_viewer(&self) {
        if !self.viewer_visible() {
            return;
        }
        self.viewer_width.set(self.viewer.view.frame().size.width);
        self.viewer.view.setHidden(true);
        self.split.adjustSubviews();
        self.relayout_header_title();
    }

    pub fn layout_traffic_lights(&self) {
        traffic::layout(&self.window);
    }

    /// Frame for a terminal view: the whole column below `terminal_top`.
    pub fn terminal_frame(&self) -> NSRect {
        let bounds = self.terminals.bounds();
        let height = (bounds.size.height - self.terminal_top.get()).max(1.0);
        rect(0.0, 0.0, bounds.size.width, height)
    }

    pub fn set_terminal_padding(&self, padding_y: f64) {
        self.terminal_padding_y.set(padding_y);
        self.align_terminal_top();
    }

    /// Terminal cell height in points (changes with font size and `adjust-cell-height`).
    pub fn set_terminal_line_height(&self, height: f64) {
        self.terminal_line_height.set(height);
        self.align_terminal_top();
    }

    /// Line the centre of the first terminal row up with the centre of the first tab title
    /// (SPEC §3.7.4): the terminal view starts above `CONTENT_TOP` by padding plus half a cell.
    pub(crate) fn align_terminal_top(&self) {
        let title_center = theme::layout().first_title_center();
        let first_row_center =
            self.terminal_padding_y.get() + self.terminal_line_height.get() / 2.0;
        let top = (title_center - first_row_center).max(0.0);
        if (top - self.terminal_top.replace(top)).abs() < f64::EPSILON {
            return;
        }
        let frame = self.terminal_frame();
        for view in self.terminals.subviews().iter() {
            if view.downcast_ref::<TerminalView>().is_some() {
                view.setFrame(frame);
            }
        }
    }

    /// Add a terminal view below the floating pills.
    pub fn add_terminal_view(&self, view: &NSView) {
        view.setFrame(self.terminal_frame());
        self.terminals.addSubview_positioned_relativeTo(
            view,
            NSWindowOrderingMode::Below,
            Some(&self.banner.view),
        );
    }

    pub fn set_title(&self, title: &str) {
        self.window.setTitle(&NSString::from_str(title));
    }

    /// Show the active tab's title in the header row (SPEC §3.2.5). Called on title and
    /// active-tab change events only; identical text is deduplicated by the label.
    pub fn set_header_title(&self, title: Option<&str>, hue: Option<theme::Rgba>) {
        self.header_title.set_text(title, hue);
        self.header_title
            .layout(&self.terminals, !self.sidebar_collapsed());
    }

    /// Re-place the header label; the horizontal inset depends on the sidebar's visibility.
    pub fn relayout_header_title(&self) {
        self.header_title
            .layout(&self.terminals, !self.sidebar_collapsed());
    }

    /// What the header row currently shows (`None` while hidden), for the input driver.
    #[cfg(debug_assertions)]
    pub fn header_title_text(&self) -> Option<String> {
        self.header_title.text()
    }

    /// The hue dot's position relative to the centred title (`expect-header-dot-before-title`).
    #[cfg(debug_assertions)]
    pub fn header_dot_placement(&self) -> (Option<f64>, f64) {
        self.header_title.dot_placement()
    }

    /// The hue the header dot shows, if any (`None` while hidden): the input driver's
    /// `expect-header-dot` compares it with the active tab's hue in the current theme.
    #[cfg(debug_assertions)]
    pub fn header_dot(&self) -> Option<theme::Rgba> {
        self.header_title.dot()
    }

    /// The exit banner's text, `None` while hidden (the input driver's `expect-banner`).
    #[cfg(debug_assertions)]
    pub fn banner_text(&self) -> Option<String> {
        if self.banner.view.isHidden() {
            return None;
        }
        Some(self.banner.text())
    }

    pub fn show_banner(&self, text: Option<&str>) {
        let Some(text) = text else {
            self.banner.view.setHidden(true);
            return;
        };
        self.banner.set_text(text);
        let size = self.banner.layout(Some(theme::current().status_error));
        let column_width = self.terminals.bounds().size.width;
        let x = ((column_width - size.width) / 2.0).round();
        let frame = rect(x, theme::POPOVER_MARGIN, size.width, size.height);
        self.banner.view.setFrame(frame);
        self.banner.view.setHidden(false);
    }

    pub fn set_link(&self, url: Option<&str>) {
        let Some(url) = url else {
            self.link.view.setHidden(true);
            return;
        };
        self.link.set_text(url);
        self.link
            .set_truncation(NSLineBreakMode::ByTruncatingMiddle);
        let size = self.link.layout(None);
        let column_width = self.terminals.bounds().size.width;
        let width = self
            .link
            .constrain_label_width(size, column_width * LINK_MAX_WIDTH_SHARE);
        let banner_showing = !self.banner.view.isHidden();
        let y = if banner_showing {
            2.0 * theme::POPOVER_MARGIN + self.banner.view.frame().size.height
        } else {
            theme::POPOVER_MARGIN
        };
        self.link
            .view
            .setFrame(rect(theme::POPOVER_MARGIN, y, width, size.height));
        self.link.view.setHidden(false);
    }

    /// Window surface, appearance and pills follow the theme (SPEC §3.7.1a).
    pub fn apply_theme(&self) {
        let theme = theme::current();
        self.apply_surface(&theme);
        let name = if theme.dark {
            "NSAppearanceNameDarkAqua"
        } else {
            "NSAppearanceNameAqua"
        };
        let appearance = NSAppearance::appearanceNamed(&NSString::from_str(name));
        self.window.setAppearance(appearance.as_deref());
        self.banner.apply_theme();
        self.link.apply_theme();
        self.notice.apply_theme();
        self.find.apply_theme();
        self.viewer.apply_theme();
        self.header_title.apply_theme();
        self.header_title
            .layout(&self.terminals, !self.sidebar_collapsed());
        self.align_terminal_top();
    }

    /// Opaque terminal-coloured window, or a see-through window over a vibrant sidebar
    /// (opt-in, SPEC §3.7.1b). The terminal column always paints its own background.
    fn apply_surface(&self, theme: &theme::Theme) {
        let vibrancy = theme::layout().vibrancy;
        if self.window.isOpaque() == vibrancy {
            self.window.setOpaque(!vibrancy);
        }
        let window_color = if vibrancy {
            theme::Rgba::CLEAR
        } else {
            theme.surface_terminal
        };
        self.window.setBackgroundColor(Some(&window_color.ns()));
        self.terminals.setWantsLayer(true);
        if let Some(layer) = self.terminals.layer() {
            layer.setBackgroundColor(Some(&theme.surface_terminal.cg()));
        }
    }

    /// Show the find pill top-right and put the caret in its field. At the minimum window
    /// width with a wide sidebar the column can be narrower than the pill: it stays inside.
    pub fn show_find(&self, needle: &str) {
        let column = self.terminals.bounds().size;
        let size = self.find.size();
        let x = (column.width - theme::POPOVER_MARGIN - size.width).max(0.0);
        let y = (column.height - theme::POPOVER_MARGIN - size.height).max(0.0);
        self.find.view.setFrame(rect(x, y, size.width, size.height));
        let was_visible = self.find.is_visible();
        self.find.show(needle);
        if !was_visible {
            self.find.focus(&self.window);
        }
    }

    pub fn focus_find(&self) {
        self.find.focus(&self.window);
    }

    pub fn hide_find(&self) {
        self.find.hide();
    }

    pub fn find_visible(&self) -> bool {
        self.find.is_visible()
    }

    /// The find field's current text (the input driver's `expect-find-text`).
    #[cfg(debug_assertions)]
    pub fn find_field_text(&self) -> String {
        self.find.field_text()
    }

    pub fn set_find_counts(&self, total: Option<i64>, selected: Option<i64>) {
        self.find.set_counts(total, selected);
    }
}
