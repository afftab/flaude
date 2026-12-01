//! The Settings window's content: one reused native window, 520 pt wide, tokens only,
//! controls on the same 20 pt left axis as the sidebar (SPEC §3.14.1–3.14.2).
//!
//! Rows are laid out top-down in window points and converted to AppKit's bottom-left
//! origin once the total height is known (the height comes from the content, so it is only
//! known after every row exists).

use super::controls::{self, Mediator};
use super::state::Snapshot;
use crate::theme;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;

/// Fixed window width (SPEC §3.14.1).
pub const WIDTH: f64 = 520.0;
/// The one left axis, shared with the sidebar (SPEC §3.7.4 `ALIGN_X`).
const AXIS: f64 = theme::ALIGN_X;
const RIGHT: f64 = WIDTH - theme::ALIGN_X;
const ROW_HEIGHT: f64 = 32.0;
const SECTION_GAP: f64 = 24.0;
const HEADING_HEIGHT: f64 = 16.0;
const TOP_PAD: f64 = 44.0;
const BOTTOM_PAD: f64 = 20.0;
const POPUP_WIDTH: f64 = 248.0;
const SEGMENT_WIDTH: f64 = 252.0;
const BUTTON_WIDTH: f64 = 176.0;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub struct ContentIvars;

define_class!(
    // SAFETY: NSView subclass without Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeSettingsContent"]
    #[ivars = ContentIvars]
    pub struct SettingsContent;

    impl SettingsContent {
        /// Top-down layout: the scroll view starts at the top of the column.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// ⌘W closes the Settings window, not the active tab (SPEC §3.14.1). The key
        /// window's view hierarchy sees key equivalents before the menu bar, whose ⌘W
        /// item targets the app delegate.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: Option<&NSEvent>) -> objc2::runtime::Bool {
            match self.handle_key_equivalent(event) {
                KeyResult::Handled => objc2::runtime::Bool::YES,
                KeyResult::Pass => objc2::runtime::Bool::NO,
            }
        }

        /// Esc closes the window too (plain Esc is not a key equivalent, so it arrives as
        /// a plain keyDown; controls pass it up the responder chain).
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: Option<&NSEvent>) {
            if self.handle_escape(event) {
                return;
            }
            // SAFETY: AppKit call with the event we were handed.
            unsafe { msg_send![super(self), keyDown: event] }
        }
    }

    unsafe impl NSObjectProtocol for SettingsContent {}
    unsafe impl NSUserInterfaceItemIdentification for SettingsContent {}
);

/// Whether a key method consumed the event.
enum KeyResult {
    Handled,
    Pass,
}

impl SettingsContent {
    fn new(mtm: MainThreadMarker) -> Retained<SettingsContent> {
        let this = mtm.alloc::<SettingsContent>().set_ivars(ContentIvars);
        // SAFETY: NSView designated initialiser.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// ⌘W (before the menu's tab-closing ⌘W sees it).
    fn handle_key_equivalent(&self, event: Option<&NSEvent>) -> KeyResult {
        let Some(event) = event else {
            return KeyResult::Pass;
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
            && let Some(window) = self.window()
        {
            window.performClose(None);
            return KeyResult::Handled;
        }
        KeyResult::Pass
    }

    /// Esc (a plain keyDown, not a key equivalent).
    fn handle_escape(&self, event: Option<&NSEvent>) -> bool {
        let Some(event) = event else {
            return false;
        };
        let escape_key = NSString::from_str("\u{1b}");
        if event.characters() != Some(escape_key) {
            return false;
        }
        if let Some(window) = self.window() {
            window.performClose(None);
        }
        true
    }
}

/// A text label and the font role it re-themes with.
struct Label {
    field: Retained<NSTextField>,
    heading: bool,
}

/// A subview whose frame is known in top-left coordinates, applied once the content height
/// is final.
struct Pending {
    view: Retained<NSView>,
    x: f64,
    top: f64,
    width: f64,
    height: f64,
}

/// Everything the section builders share, keeping their argument lists inside the gates.
struct Builder<'a> {
    mtm: MainThreadMarker,
    mediator: &'a Mediator,
    top: f64,
    labels: Vec<Label>,
    pending: Vec<Pending>,
    /// Every control that must be disabled while the config file is invalid.
    edit_controls: Vec<Retained<NSControl>>,
}

impl Builder<'_> {
    fn heading(&mut self, text: &str) {
        let field = text_label(self.mtm, text);
        let top = self.reserve(HEADING_HEIGHT, 8.0);
        self.hold(&field, AXIS, top, WIDTH - 2.0 * AXIS, HEADING_HEIGHT);
        self.labels.push(Label {
            field,
            heading: true,
        });
    }

    /// Reserve a control row; returns its top edge.
    fn row(&mut self) -> f64 {
        self.reserve(ROW_HEIGHT, 4.0)
    }

    fn gap(&mut self) {
        self.top += SECTION_GAP - 4.0;
    }

    fn reserve(&mut self, height: f64, after: f64) -> f64 {
        let top = self.top;
        self.top += height + after;
        top
    }

    fn hold(&mut self, view: &NSView, x: f64, top: f64, width: f64, height: f64) {
        self.pending.push(Pending {
            view: view.retain(),
            x,
            top,
            width,
            height,
        });
    }

    /// A switch row: label at the axis, switch right-aligned.
    fn switch_row(&mut self, text: &str, identifier: &str) -> Retained<NSSwitch> {
        let top = self.row();
        let field = text_label(self.mtm, text);
        set_identifier(&*field, &format!("{identifier}.label"));
        self.hold(&field, AXIS, top + 6.0, 320.0, HEADING_HEIGHT);
        self.labels.push(Label {
            field,
            heading: false,
        });
        let switch = make_switch(self.mtm, self.mediator, identifier);
        // The native switch draws its track at its intrinsic size (54x24 on macOS 26) centred
        // on the frame, overflowing a 40x20 frame on every side. The frame is that size, so
        // the frame is the track and the accent fill below covers all of it.
        let size = switch.intrinsicContentSize();
        let width = if size.width > 0.0 { size.width } else { 40.0 };
        let height = if size.height > 0.0 { size.height } else { 20.0 };
        self.hold(&switch, RIGHT - width, top + 6.0, width, height);
        self.edit_controls.push(as_control(&switch));
        switch
    }

    /// A pop-up row: label at the axis, pop-up right-aligned.
    fn popup_row(&mut self, text: &str, identifier: &str) -> Retained<NSPopUpButton> {
        let top = self.row();
        let field = text_label(self.mtm, text);
        set_identifier(&*field, &format!("{identifier}.label"));
        self.hold(&field, AXIS, top + 8.0, 200.0, HEADING_HEIGHT);
        self.labels.push(Label {
            field,
            heading: false,
        });
        let popup = make_popup(self.mtm, self.mediator, identifier);
        self.hold(&popup, RIGHT - POPUP_WIDTH, top + 3.0, POPUP_WIDTH, 26.0);
        self.edit_controls.push(as_control(&popup));
        popup
    }

    /// The mode segment row (Appearance).
    fn segment_row(&mut self, text: &str, identifier: &str) -> Retained<NSSegmentedControl> {
        let top = self.row();
        let field = text_label(self.mtm, text);
        set_identifier(&*field, &format!("{identifier}.label"));
        self.hold(&field, AXIS, top + 8.0, 200.0, HEADING_HEIGHT);
        self.labels.push(Label {
            field,
            heading: false,
        });
        let segment = make_segment(self.mtm, self.mediator);
        self.hold(
            &segment,
            RIGHT - SEGMENT_WIDTH,
            top + 4.0,
            SEGMENT_WIDTH,
            24.0,
        );
        self.edit_controls.push(as_control(&segment));
        segment
    }

    /// A row of one or two left-aligned buttons.
    fn button_row(&mut self, buttons: &[(&str, &str)]) -> Vec<Retained<NSButton>> {
        let top = self.row();
        let mut made = Vec::new();
        let mut x = AXIS;
        for (text, identifier) in buttons {
            let button = make_button(self.mtm, self.mediator, text, identifier);
            self.hold(&button, x, top + 2.0, BUTTON_WIDTH, 28.0);
            x += BUTTON_WIDTH + 8.0;
            made.push(button);
        }
        made
    }
}

/// Upcast any control to `NSControl` (an Objective-C superclass, so always valid).
fn as_control<T: Message>(control: &Retained<T>) -> Retained<NSControl> {
    // SAFETY: NSControl is a superclass of every type this is called with; an upcast
    // never changes the object, only the static type.
    unsafe { Retained::cast_unchecked(control.clone()) }
}

fn text_label(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    field.setEditable(false);
    field.setSelectable(false);
    field.setBezeled(false);
    field.setDrawsBackground(false);
    field
}

fn set_identifier<T>(view: &T, identifier: &str)
where
    T: NSUserInterfaceItemIdentification + Message,
{
    view.setIdentifier(Some(&NSString::from_str(identifier)));
}

define_class!(
    // SAFETY: NSSwitch subclass without Drop.
    #[unsafe(super(NSSwitch))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeAccentSwitch"]
    pub struct AccentSwitch;

    impl AccentSwitch {
        /// Draw through `drawRect:` instead of the layer tree, so the custom track below
        /// is the one that shows (the switch's `updateLayer` would paint AppKit's track).
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> objc2::runtime::Bool {
            objc2::runtime::Bool::NO
        }

        /// Paint the ON track in the theme accent. AppKit's track follows the system
        /// accent, `NSSwitch` has no public `contentTintColor`, and its runtime
        /// `trackColor` is ignored by the macOS 27 switch style, so the track is drawn
        /// here; the native knob, tracking and accessibility are untouched. The frame is the
        /// switch's intrinsic size, which is the size the native track is drawn at, so
        /// `bounds` is the whole track and the fill covers it edge to edge (same capsule
        /// radius as the native track: half the height).
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            if self.state() != NSControlStateValueOn {
                // SAFETY: the superclass draws the native OFF track; `dirty` is the area to
                // redraw.
                unsafe {
                    let _: () = msg_send![super(self), drawRect: dirty];
                }
                return;
            }
            let bounds = self.bounds();
            let radius = bounds.size.height / 2.0;
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                bounds,
                radius,
                radius,
            );
            theme::current().accent.ns().setFill();
            path.fill();
        }
    }

    unsafe impl NSObjectProtocol for AccentSwitch {}
);

impl AccentSwitch {
    /// A fresh switch (zero frame; the Settings layout places it).
    fn fresh(mtm: MainThreadMarker) -> Retained<NSSwitch> {
        let this = mtm.alloc::<AccentSwitch>().set_ivars(());
        // SAFETY: `this` is a freshly allocated AccentSwitch and `initWithFrame:` is the
        // NSView designated initialiser.
        let switch: Retained<AccentSwitch> =
            unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        Retained::into_super(switch)
    }
}

fn make_switch(mtm: MainThreadMarker, mediator: &Mediator, identifier: &str) -> Retained<NSSwitch> {
    let switch = AccentSwitch::fresh(mtm);
    set_identifier(&*switch, identifier);
    controls::wire(mediator, &switch, sel!(switchChanged:));
    switch
}

fn make_popup(
    mtm: MainThreadMarker,
    mediator: &Mediator,
    identifier: &str,
) -> Retained<NSPopUpButton> {
    let popup =
        NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
    set_identifier(&*popup, identifier);
    controls::wire(mediator, &popup, sel!(popupChanged:));
    popup
}

fn make_segment(mtm: MainThreadMarker, mediator: &Mediator) -> Retained<NSSegmentedControl> {
    let segment = NSSegmentedControl::initWithFrame(NSSegmentedControl::alloc(mtm), NSRect::ZERO);
    segment.setSegmentCount(3);
    for (index, label) in ["System", "Light", "Dark"].iter().enumerate() {
        segment.setLabel_forSegment(&NSString::from_str(label), index as isize);
    }
    segment.setTrackingMode(NSSegmentSwitchTracking::SelectOne);
    set_identifier(&*segment, controls::id::MODE);
    controls::wire(mediator, &segment, sel!(segmentChanged:));
    segment
}

fn make_button(
    mtm: MainThreadMarker,
    mediator: &Mediator,
    text: &str,
    identifier: &str,
) -> Retained<NSButton> {
    let button = NSButton::initWithFrame(NSButton::alloc(mtm), NSRect::ZERO);
    button.setTitle(&NSString::from_str(text));
    // `Rounded` is a deprecated alias of `Push` in AppKit.
    button.setBezelStyle(NSBezelStyle::Push);
    set_identifier(&*button, identifier);
    controls::wire(mediator, &button, sel!(buttonClicked:));
    button
}

/// The invalid-config message row: text plus an Open config file button (SPEC §3.14.5).
fn message_row(builder: &mut Builder) -> (Retained<NSTextField>, Retained<NSButton>) {
    let top = builder.reserve(40.0, 12.0);
    let field = text_label(builder.mtm, "");
    builder.hold(
        &field,
        AXIS,
        top,
        WIDTH - 2.0 * AXIS - BUTTON_WIDTH - 8.0,
        40.0,
    );
    builder.labels.push(Label {
        field: field.clone(),
        heading: false,
    });
    let button = make_button(
        builder.mtm,
        builder.mediator,
        "Open config file",
        controls::id::OPEN_CONFIG,
    );
    builder.hold(&button, RIGHT - BUTTON_WIDTH, top + 6.0, BUTTON_WIDTH, 28.0);
    (field, button)
}

/// Section builders return their controls for refresh.
struct AppearanceControls {
    mode: Retained<NSSegmentedControl>,
    light_theme: Retained<NSPopUpButton>,
    dark_theme: Retained<NSPopUpButton>,
}

fn appearance_section(builder: &mut Builder, themes: &[String]) -> AppearanceControls {
    builder.heading("Appearance");
    let mode = builder.segment_row("Mode", controls::id::MODE);
    let light = builder.popup_row("Light theme", controls::id::LIGHT_THEME);
    let dark = builder.popup_row("Dark theme", controls::id::DARK_THEME);
    fill_theme_popup(&light, themes);
    fill_theme_popup(&dark, themes);
    builder.gap();
    AppearanceControls {
        mode,
        light_theme: light,
        dark_theme: dark,
    }
}

fn fill_theme_popup(popup: &NSPopUpButton, themes: &[String]) {
    popup.removeAllItems();
    for name in themes {
        popup.addItemWithTitle(&NSString::from_str(name));
    }
}

struct SidebarControls {
    compact: Retained<NSSwitch>,
    show_path: Retained<NSSwitch>,
    tab_colors: Retained<NSSwitch>,
}

fn sidebar_section(builder: &mut Builder) -> SidebarControls {
    builder.heading("Sidebar");
    let compact = builder.switch_row("Compact rows", controls::id::COMPACT);
    let show_path = builder.switch_row("Show path", controls::id::SHOW_PATH);
    // SPEC §3.16.4: the Sidebar group has three rows.
    let tab_colors = builder.switch_row("Tab colors", controls::id::TAB_COLORS);
    builder.gap();
    SidebarControls {
        compact,
        show_path,
        tab_colors,
    }
}

struct TabsControls {
    restore_tabs: Retained<NSSwitch>,
    confirm_close_busy: Retained<NSSwitch>,
}

fn tabs_section(builder: &mut Builder) -> TabsControls {
    builder.heading("Tabs");
    let restore_tabs = builder.switch_row("Reopen tabs on launch", controls::id::RESTORE_TABS);
    let confirm_close_busy = builder.switch_row(
        "Confirm closing a busy tab",
        controls::id::CONFIRM_CLOSE_BUSY,
    );
    builder.gap();
    TabsControls {
        restore_tabs,
        confirm_close_busy,
    }
}

struct NotificationsControls {
    enabled: Retained<NSSwitch>,
}

/// The Claude Code section: the one switch that keeps the hooks installed (SPEC §3.8.5).
fn agents_section(builder: &mut Builder) -> Retained<NSSwitch> {
    builder.heading("Claude Code");
    let install_hooks = builder.switch_row("Install agent hooks", controls::id::INSTALL_HOOKS);
    builder.gap();
    install_hooks
}

fn notifications_section(builder: &mut Builder) -> NotificationsControls {
    builder.heading("Notifications");
    let enabled = builder.switch_row("Enabled", controls::id::NOTIFICATIONS_ENABLED);
    builder.gap();
    NotificationsControls { enabled }
}

/// The footer buttons carry no section heading (SPEC §3.14.2).
struct FooterControls {
    open_config: Retained<NSButton>,
    agent_setup: Retained<NSButton>,
}

fn footer_section(builder: &mut Builder) -> FooterControls {
    let buttons = builder.button_row(&[
        ("Open config file", controls::id::OPEN_CONFIG),
        ("Set Up Agent Status…", controls::id::AGENT_SETUP),
    ]);
    let mut buttons = buttons.into_iter();
    FooterControls {
        open_config: buttons.next().expect("open button"),
        agent_setup: buttons.next().expect("agent setup button"),
    }
}

/// Every control handle the window needs after building.
pub struct Controls {
    mode: Retained<NSSegmentedControl>,
    light_theme: Retained<NSPopUpButton>,
    dark_theme: Retained<NSPopUpButton>,
    compact: Retained<NSSwitch>,
    show_path: Retained<NSSwitch>,
    tab_colors: Retained<NSSwitch>,
    restore_tabs: Retained<NSSwitch>,
    confirm_close_busy: Retained<NSSwitch>,
    notifications_enabled: Retained<NSSwitch>,
    install_hooks: Retained<NSSwitch>,
    /// Kept so the buttons stay alive; their actions need no refresh.
    _footer: (Retained<NSButton>, Retained<NSButton>),
    message: Retained<NSTextField>,
    message_open: Retained<NSButton>,
    labels: Vec<Label>,
    edit_controls: Vec<Retained<NSControl>>,
    content: Retained<SettingsContent>,
}

impl Controls {
    /// Build the full hierarchy into a fresh content view.
    pub fn build(mtm: MainThreadMarker, mediator: &Mediator, themes: &[String]) -> Controls {
        let mut builder = Builder {
            mtm,
            mediator,
            top: TOP_PAD,
            labels: Vec::new(),
            pending: Vec::new(),
            edit_controls: Vec::new(),
        };
        let appearance = appearance_section(&mut builder, themes);
        let sidebar = sidebar_section(&mut builder);
        let tabs = tabs_section(&mut builder);
        let notifications = notifications_section(&mut builder);
        let install_hooks = agents_section(&mut builder);
        let footer = footer_section(&mut builder);
        let (message, message_open) = message_row(&mut builder);
        let height = builder.top - 4.0 + BOTTOM_PAD;
        let content = SettingsContent::new(mtm);
        set_identifier(&*content, controls::id::WINDOW);
        content.setFrame(rect(0.0, 0.0, WIDTH, height));
        // The column is flipped: `top` is already the y origin.
        for pending in &builder.pending {
            pending
                .view
                .setFrame(rect(pending.x, pending.top, pending.width, pending.height));
            content.addSubview(&pending.view);
        }
        Controls {
            mode: appearance.mode,
            light_theme: appearance.light_theme,
            dark_theme: appearance.dark_theme,
            compact: sidebar.compact,
            show_path: sidebar.show_path,
            tab_colors: sidebar.tab_colors,
            restore_tabs: tabs.restore_tabs,
            confirm_close_busy: tabs.confirm_close_busy,
            notifications_enabled: notifications.enabled,
            install_hooks,
            _footer: (footer.open_config, footer.agent_setup),
            message,
            message_open,
            labels: builder.labels,
            edit_controls: builder.edit_controls,
            content,
        }
    }

    /// The content view to install as the window's content.
    pub fn content_view(&self) -> &SettingsContent {
        &self.content
    }

    /// Give the column the keyboard responder chain of `window`.
    pub fn make_first_responder(&self, window: &NSWindow) {
        window.makeFirstResponder(Some(&self.content));
    }

    /// The height the window's content needs.
    pub fn content_height(&self) -> f64 {
        self.content.frame().size.height
    }

    /// Point every control at the values in `snapshot` (never fires an action, so a reload
    /// cannot loop back into a write).
    pub fn refresh(&self, snapshot: &Snapshot) {
        let mode_segment = controls::mode_segment(snapshot.mode.unwrap_or_default());
        if self.mode.selectedSegment() != mode_segment {
            self.mode.setSelectedSegment(mode_segment);
        }
        self.set_switch(&self.compact, snapshot.compact);
        self.set_switch(&self.show_path, snapshot.show_path);
        self.set_switch(&self.tab_colors, snapshot.tab_colors);
        self.set_switch(&self.restore_tabs, snapshot.restore_tabs);
        self.set_switch(&self.confirm_close_busy, snapshot.confirm_close_busy);
        self.set_switch(&self.notifications_enabled, snapshot.notifications_enabled);
        self.set_switch(&self.install_hooks, snapshot.install_hooks);
        self.select_theme(&self.light_theme, &snapshot.light_theme);
        self.select_theme(&self.dark_theme, &snapshot.dark_theme);
        self.refresh_invalid_state(snapshot);
    }

    fn refresh_invalid_state(&self, snapshot: &Snapshot) {
        let invalid = snapshot.config_error.is_some();
        for control in &self.edit_controls {
            control.setEnabled(!invalid);
        }
        // The footer buttons stay usable in that state (SPEC §3.14.5).
        self._footer.0.setEnabled(true);
        self.message_open.setEnabled(true);
        let text = match &snapshot.config_error {
            Some(error) => format!(
                "config.toml could not be read, so settings are disabled until it is fixed:\n{error}"
            ),
            None => String::new(),
        };
        self.message.setHidden(!invalid);
        self.message_open.setHidden(!invalid);
        set_text(&self.message, &text);
    }

    fn set_switch(&self, switch: &NSSwitch, on: bool) {
        let wanted = if on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        };
        if switch.state() != wanted {
            switch.setState(wanted);
        }
    }

    /// Show the resolved name of one side (SPEC §3.14.3: the pop-ups show the resolved
    /// names). A resolved name missing from the items (an absolute-path theme, or a theme
    /// installed after the items were built) is added, so the pop-up never shows a
    /// different theme than the one in effect.
    fn select_theme(&self, popup: &NSPopUpButton, resolved: &str) {
        let current = popup
            .selectedItem()
            .map(|item| item.title().to_string())
            .unwrap_or_default();
        if current == resolved {
            return;
        }
        let title = NSString::from_str(resolved);
        if popup.itemWithTitle(&title).is_none() {
            popup.addItemWithTitle(&title);
        }
        popup.selectItemWithTitle(&title);
    }

    /// Rebuild both theme pop-ups' items (no action fires; `refresh` re-selects).
    pub fn set_theme_items(&self, themes: &[String]) {
        fill_theme_popup(&self.light_theme, themes);
        fill_theme_popup(&self.dark_theme, themes);
    }
    /// Colours and fonts follow the theme tokens (SPEC §3.14.1).
    pub fn apply_theme(&self) {
        let theme = theme::current();
        for switch in [
            &self.compact,
            &self.show_path,
            &self.tab_colors,
            &self.restore_tabs,
            &self.confirm_close_busy,
            &self.notifications_enabled,
            &self.install_hooks,
        ] {
            // The on track is painted from the theme, so it must redraw on a theme change.
            NSView::setNeedsDisplay(switch, true);
        }
        let fonts = theme::fonts();
        for label in &self.labels {
            let font = if label.heading {
                fonts.path.clone()
            } else {
                fonts.title.clone()
            };
            label.field.setFont(Some(&font));
            let color = if label.heading {
                theme.text_muted
            } else {
                theme.text_normal
            };
            label.field.setTextColor(Some(&color.ns()));
        }
    }
}

fn set_text(field: &NSTextField, text: &str) {
    field.setStringValue(&NSString::from_str(text));
}
