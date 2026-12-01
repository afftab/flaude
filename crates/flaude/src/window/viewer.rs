//! The sub-agent viewer panel (SPEC §3.18): a read-only text view beside the terminal that
//! shows one sub-agent's transcript. It draws the styled spans `subagent_view::render` makes;
//! what goes in them, and when, is the controller's business.

use crate::subagent_view::{Span, Style};
use crate::theme::{self, Rgba};
use crate::widgets::{HoverFill, IconButton, IconSpec};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;

/// Width the panel opens at (points); the divider can move it (SPEC §3.18).
pub const DEFAULT_WIDTH: f64 = 380.0;
/// Narrowest the panel may be dragged to.
pub const MIN_WIDTH: f64 = 260.0;
/// Narrowest the terminal column may become while the panel is open.
pub const MIN_TERMINAL_WIDTH: f64 = 320.0;
const MARGIN: f64 = 16.0;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// The panel and the handles its updates need.
pub struct ViewerPanel {
    pub view: Retained<NSView>,
    heading: Retained<NSTextField>,
    text: Retained<NSTextView>,
    /// Kept alive: it owns the click action.
    _close: Retained<IconButton>,
    /// What is on screen, so a theme change can redraw it in the new colours.
    shown: RefCell<Vec<Span>>,
}

impl ViewerPanel {
    /// A hidden panel; `on_close` runs when its × is clicked.
    pub fn new(mtm: MainThreadMarker, on_close: impl Fn() + 'static) -> ViewerPanel {
        let frame = rect(0.0, 0.0, DEFAULT_WIDTH, 600.0);
        let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewHeightSizable
                | NSAutoresizingMaskOptions::ViewMinXMargin,
        );
        view.setWantsLayer(true);
        view.setHidden(true);

        let heading = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        heading.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        heading.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin,
        );
        view.addSubview(&heading);

        let spec = IconSpec {
            symbol: "xmark",
            point_size: theme::ICON_SMALL,
            diameter: theme::ICON_HIT,
            hover_fill: HoverFill::Pressed,
        };
        let close = IconButton::new(mtm, &spec, on_close);
        close.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMinYMargin,
        );
        view.addSubview(&close);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let text = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
        text.setEditable(false);
        text.setSelectable(true);
        text.setDrawsBackground(false);
        text.setRichText(true);
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        text.setTextContainerInset(NSSize::new(MARGIN - 5.0, 8.0));
        scroll.setDocumentView(Some(&text));
        view.addSubview(&scroll);

        let panel = ViewerPanel {
            view,
            heading,
            text,
            _close: close,
            shown: RefCell::new(Vec::new()),
        };
        panel.layout();
        panel.apply_theme();
        panel
    }

    /// Place the heading, the × and the scroll view for the current size.
    pub fn layout(&self) {
        let size = self.view.bounds().size;
        let header = theme::HEADER_HEIGHT;
        let hit = theme::ICON_HIT;
        let top = size.height - header;
        self.heading.setFrame(rect(
            MARGIN,
            top + (header - 16.0) / 2.0,
            (size.width - MARGIN - hit - 8.0).max(0.0),
            16.0,
        ));
        self.close_frame(rect(
            size.width - hit - 8.0,
            top + (header - hit) / 2.0,
            hit,
            hit,
        ));
        if let Some(scroll) = self.view.subviews().iter().nth(2) {
            scroll.setFrame(rect(0.0, 0.0, size.width, top.max(0.0)));
        }
    }

    fn close_frame(&self, frame: NSRect) {
        self._close.setFrame(frame);
    }

    /// Colours and fonts follow the theme (SPEC §3.7); redrawn on a theme change.
    pub fn apply_theme(&self) {
        let theme = theme::current();
        if let Some(layer) = self.view.layer() {
            layer.setBackgroundColor(Some(&theme.surface_sidebar.cg()));
        }
        self.heading.setFont(Some(&theme::fonts().title));
        self.heading.setTextColor(Some(&theme.text_strong.ns()));
        self._close.refresh_theme();
        // The text already on screen takes the new colours and fonts.
        self.draw(&self.shown.borrow());
    }

    /// Put `spans` in the text view in the current theme.
    fn draw(&self, spans: &[Span]) {
        let attributed = styled(spans);
        // SAFETY: plain AppKit property read on the main thread.
        if let Some(storage) = unsafe { self.text.textStorage() } {
            storage.setAttributedString(&attributed);
        }
    }

    /// Show `heading` and the styled `spans`; stay at the end when the reader was already
    /// there (a live transcript follows its tail), else keep the position.
    pub fn set_content(&self, heading: &str, spans: &[Span]) {
        self.heading.setStringValue(&NSString::from_str(heading));
        let follow = self.is_at_end();
        *self.shown.borrow_mut() = spans.to_vec();
        self.draw(spans);
        if follow {
            self.text
                .scrollRangeToVisible(NSRange::new(self.text.string().length(), 0));
        }
    }

    /// Whether the visible area reaches the end of the text (or there is nothing to scroll).
    fn is_at_end(&self) -> bool {
        let Some(scroll) = self.text.enclosingScrollView() else {
            return true;
        };
        let visible = scroll.documentVisibleRect();
        let document = self.text.frame();
        visible.origin.y + visible.size.height >= document.size.height - 40.0
    }

    /// The text on screen (the input driver's `expect-viewer-text`).
    #[cfg(debug_assertions)]
    pub fn plain_text(&self) -> String {
        self.text.string().to_string()
    }

    /// The heading on screen (the input driver's `expect-viewer`).
    #[cfg(debug_assertions)]
    pub fn heading_text(&self) -> String {
        self.heading.stringValue().to_string()
    }
}

/// The theme colour and font for a style.
fn look(style: Style) -> (Rgba, Retained<NSFont>) {
    let theme = theme::current();
    let fonts = theme::fonts();
    match style {
        Style::Label => (theme.text_faint, fonts.hint.clone()),
        Style::Body => (theme.text_normal, fonts.title.clone()),
        Style::ToolName => (theme.text_muted, fonts.path.clone()),
        Style::Detail => (theme.text_muted, fonts.path.clone()),
        Style::Error => (theme.status_error, fonts.path.clone()),
        Style::Notice => (theme.text_muted, fonts.title.clone()),
    }
}

/// The attributed string for `spans`.
fn styled(spans: &[Span]) -> Retained<NSAttributedString> {
    let text = NSMutableAttributedString::new();
    for span in spans {
        let range = NSRange::new(text.length(), 0);
        text.replaceCharactersInRange_withString(range, &NSString::from_str(&span.text));
        let run = NSRange::new(range.location, text.length() - range.location);
        let (color, font) = look(span.style);
        let color = color.ns();
        // SAFETY: an NSFont and an NSColor are the values these attribute names expect.
        unsafe {
            text.addAttribute_value_range(NSFontAttributeName, &font, run);
            text.addAttribute_value_range(NSForegroundColorAttributeName, &color, run);
        }
    }
    Retained::into_super(text)
}
