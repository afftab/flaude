//! Assembling the sidebar's view hierarchy (SPEC §3.7.4): one flat surface, a `+` in the
//! traffic-light row, the tab list below the header, and a gear in the footer.

use super::controller::{DRAG_TYPE, SidebarController};
use super::table::FlaudeTableView;
use crate::tabs::{SharedStore, TabColor};
use crate::theme::{self, Rgba};
use crate::widgets::{HoverFill, IconButton, IconSpec};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::runtime::Sel;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::rc::Rc;

/// The pieces `Sidebar::new` needs to keep.
pub struct Parts {
    pub root: Retained<NSView>,
    pub plus: Retained<IconButton>,
    pub gear: Retained<IconButton>,
    pub controller: Retained<SidebarController>,
    /// Behind-window blur, visible only with `sidebar.vibrancy`.
    pub effect: Retained<NSVisualEffectView>,
    /// Keeps the scroll-notification registration alive.
    pub scroll_observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn resize_all() -> NSAutoresizingMaskOptions {
    NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable
}

pub fn build(mtm: MainThreadMarker, store: Rc<SharedStore>, frame: NSRect) -> Parts {
    let width = frame.size.width;
    let height = frame.size.height;
    // One flat surface: a plain layer-backed view, no vibrancy (SPEC §3.7.1b).
    let root = NSView::initWithFrame(NSView::alloc(mtm), frame);
    root.setWantsLayer(true);
    root.setAutoresizingMask(resize_all());

    let effect = build_effect(mtm, frame);
    root.addSubview(&effect);
    let controller = SidebarController::new(mtm, store);
    let plus = build_plus(mtm, width, height);
    let scroll = build_scroll(mtm, width, height);
    let table = build_table(mtm, &controller, width, scroll.frame().size.height);
    let gear = build_gear(mtm);

    scroll.setDocumentView(Some(&table));
    let scroll_observer = observe_scrolling(&scroll, &controller);
    root.addSubview(&plus);
    root.addSubview(&scroll);
    root.addSubview(&gear);
    let _ = controller.ivars().table.set(table);
    Parts {
        root,
        plus,
        gear,
        controller,
        effect,
        scroll_observer,
    }
}

/// Behind-window blur used when `sidebar.vibrancy = true` (hidden otherwise).
fn build_effect(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSVisualEffectView> {
    let effect = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
    effect.setMaterial(NSVisualEffectMaterial::Sidebar);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::Active);
    effect.setAutoresizingMask(resize_all());
    effect.setHidden(true);
    effect
}

/// Header: only a `+`, centred on the traffic lights, right-aligned to the text axis (SPEC §3.7.5a).
fn build_plus(mtm: MainThreadMarker, width: f64, height: f64) -> Retained<IconButton> {
    let spec = IconSpec {
        symbol: "plus",
        point_size: theme::ICON,
        diameter: theme::ICON_HIT,
        hover_fill: HoverFill::Hover,
    };
    let plus = IconButton::new(mtm, &spec, crate::controller::ui_new_tab);
    let glyph_inset = (theme::ICON_HIT - theme::ICON) / 2.0;
    let x = width - theme::ALIGN_X - theme::ICON_HIT + glyph_inset;
    let y = height - theme::HEADER_HEIGHT / 2.0 - theme::ICON_HIT / 2.0;
    plus.setFrame(rect(x, y, theme::ICON_HIT, theme::ICON_HIT));
    let pinned_top_right =
        NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMinYMargin;
    plus.setAutoresizingMask(pinned_top_right);
    plus
}

/// Footer: a single gear whose glyph sits on the `ALIGN_X` axis (SPEC §3.7.5e). A click
/// opens Settings; right-clicking shows the gear menu (Settings, Activity, Ghostty config).
fn build_gear(mtm: MainThreadMarker) -> Retained<IconButton> {
    let spec = IconSpec {
        symbol: "gearshape",
        point_size: theme::ICON,
        diameter: theme::ICON_HIT,
        hover_fill: HoverFill::Hover,
    };
    let gear = IconButton::new(mtm, &spec, crate::controller::ui_open_settings);
    wire_gear_menu(mtm, &gear);
    let glyph_inset = (theme::ICON_HIT - theme::ICON) / 2.0;
    let y = (theme::FOOTER_HEIGHT - theme::ICON_HIT) / 2.0;
    gear.setFrame(rect(
        theme::ALIGN_X - glyph_inset,
        y,
        theme::ICON_HIT,
        theme::ICON_HIT,
    ));
    gear.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMaxYMargin);
    gear
}

/// The gear's context menu (right-click): the same entries the SPEC's gear menu names.
fn wire_gear_menu(mtm: MainThreadMarker, gear: &IconButton) {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(""));
    let entries: [(&str, Sel); 3] = [
        ("Settings…", sel!(openSettings:)),
        ("Activity…", sel!(openActivity:)),
        ("Open Ghostty Config…", sel!(openConfig:)),
    ];
    for (title, action) in entries {
        // SAFETY: selectors are implemented by the app delegate, which outlives the menu.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(""),
            )
        };
        menu.addItem(&item);
    }
    // A view with a menu shows it on right-click by default (no target needed: the items
    // go through the responder chain to the app delegate).
    // SAFETY: plain AppKit call.
    unsafe { gear.setMenu(Some(&menu)) };
}

/// Scroll view for the table: the first row starts `CONTENT_TOP` below the window top.
fn build_scroll(mtm: MainThreadMarker, width: f64, height: f64) -> Retained<NSScrollView> {
    let list_height =
        (height - theme::CONTENT_TOP - theme::FOOTER_HEIGHT).max(theme::layout().cell_height());
    let frame = rect(0.0, theme::FOOTER_HEIGHT, width, list_height);
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setAutoresizingMask(resize_all());
    scroll
}

fn build_table(
    mtm: MainThreadMarker,
    controller: &Retained<SidebarController>,
    width: f64,
    height: f64,
) -> Retained<FlaudeTableView> {
    let table = FlaudeTableView::new(mtm, rect(0.0, 0.0, width, height));
    let column =
        NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &NSString::from_str("tab"));
    column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
    column.setMinWidth(40.0);
    column.setMaxWidth(10_000.0);
    column.setWidth(width);
    table.addTableColumn(&column);
    table.setHeaderView(None);
    table.setRowHeight(theme::layout().cell_height());
    table.setIntercellSpacing(NSSize::new(0.0, 0.0));
    table.setBackgroundColor(&NSColor::clearColor());
    table.setStyle(NSTableViewStyle::Plain);
    // Selection is unused (SPEC §7.1.3b): rows draw their own state; no system accent colour.
    table.setSelectionHighlightStyle(NSTableViewSelectionHighlightStyle::None);
    table.setColumnAutoresizingStyle(
        NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
    );
    table.setAllowsEmptySelection(true);
    table.setAllowsMultipleSelection(false);
    table.set_controller(controller);
    wire_table(&table, controller);
    table
}

/// Data source, delegate, click actions, drag and context menu.
fn wire_table(table: &FlaudeTableView, controller: &Retained<SidebarController>) {
    // SAFETY: the controller lives for the whole process (it is kept by the store observer).
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(&**controller)));
        table.setDelegate(Some(ProtocolObject::from_ref(&**controller)));
        table.setTarget(Some(controller));
        table.setAction(Some(sel!(rowClicked:)));
        table.setDoubleAction(Some(sel!(doubleClicked:)));
    }
    let drag_types = NSArray::from_slice(&[&*NSString::from_str(DRAG_TYPE)]);
    table.registerForDraggedTypes(&drag_types);
    table.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);
    table.setDraggingDestinationFeedbackStyle(NSTableViewDraggingDestinationFeedbackStyle::Gap);
    let menu = build_context_menu(table.mtm(), controller);
    // SAFETY: plain AppKit call.
    unsafe { table.setMenu(Some(&menu)) };
}

/// Context menu (SPEC §3.4.7); native AppKit styling (SPEC §3.7.5h).
fn build_context_menu(
    mtm: MainThreadMarker,
    controller: &Retained<SidebarController>,
) -> Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(""));
    let entries = [
        ("Rename", sel!(ctxRename:)),
        ("Duplicate", sel!(ctxDuplicate:)),
        ("Pin Tab", sel!(ctxPin:)),
        ("Detach from Parent", sel!(ctxDetach:)),
        ("Close", sel!(ctxClose:)),
        ("Close Others", sel!(ctxCloseOthers:)),
        ("Copy Working Directory", sel!(ctxCopyCwd:)),
        ("Reveal in Finder", sel!(ctxReveal:)),
    ];
    for (title, action) in entries {
        // SAFETY: selectors are implemented by `SidebarController`, which outlives the menu.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(""),
            )
        };
        // SAFETY: the target outlives the menu.
        unsafe { item.setTarget(Some(controller)) };
        menu.addItem(&item);
    }
    // The Color submenu (SPEC §3.16.2): eight swatches plus Automatic.
    // SAFETY: plain AppKit initialiser with a plain title and no action.
    let color = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Color"),
            None,
            &NSString::from_str(""),
        )
    };
    color.setSubmenu(Some(&color_menu(mtm, controller)));
    menu.addItem(&color);
    menu.setDelegate(Some(ProtocolObject::from_ref(&**controller)));
    menu
}

/// Tag of the Automatic entry (a real slot is always 0..8).
pub const COLOR_AUTOMATIC: isize = -1;

/// The eight palette swatches plus Automatic (SPEC §3.16.2). A swatch's tag is its slot;
/// the check mark marks the tab's current choice and is updated when the menu opens.
fn color_menu(mtm: MainThreadMarker, controller: &Retained<SidebarController>) -> Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Color"));
    for (slot, name) in theme::HUE_NAMES.into_iter().enumerate() {
        let title = name.chars().next().map_or_else(String::new, |first| {
            format!("{}{}", first.to_uppercase(), &name[first.len_utf8()..])
        });
        // SAFETY: the action is implemented by the controller, which outlives the menu.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(&title),
                Some(sel!(ctxColor:)),
                &NSString::from_str(""),
            )
        };
        item.setTag(slot as isize);
        // SAFETY: the target outlives the menu.
        unsafe { item.setTarget(Some(controller)) };
        menu.addItem(&item);
    }
    // SAFETY: the action is implemented by the controller, which outlives the menu.
    let automatic = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Automatic"),
            Some(sel!(ctxColor:)),
            &NSString::from_str(""),
        )
    };
    automatic.setTag(COLOR_AUTOMATIC);
    // SAFETY: the target outlives the menu.
    unsafe { automatic.setTarget(Some(controller)) };
    menu.addItem(&automatic);
    menu
}

/// A small coloured circle for a swatch (SPEC §3.16.2).
fn swatch(color: Rgba) -> Retained<NSImage> {
    let handler = block2::RcBlock::new(move |rect: NSRect| -> objc2::runtime::Bool {
        let path = NSBezierPath::bezierPathWithOvalInRect(rect);
        color.ns().setFill();
        path.fill();
        objc2::runtime::Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(
        NSSize::new(theme::ICON, theme::ICON),
        false,
        &handler,
    )
}

/// Refresh the swatches and the check mark for `tab`'s current choice (SPEC §3.16.2), and
/// hide the whole entry when `sidebar.tab_colors` is off (SPEC §3.16.4).
pub fn sync_color_menu(menu: &NSMenu, tab: Option<TabColor>) {
    let shown = theme::layout().tab_colors;
    for item in menu.itemArray().iter() {
        if item.title().to_string() != "Color" {
            continue;
        }
        item.setHidden(!shown);
        let Some(submenu) = item.submenu() else {
            continue;
        };
        for entry in submenu.itemArray().iter() {
            let tag = entry.tag();
            let checked = match (tab, tag) {
                (Some(color), tag) if tag == COLOR_AUTOMATIC => color.explicit.is_none(),
                (Some(color), tag) => color.explicit == Some(tag as u8),
                (None, _) => false,
            };
            let state = if checked {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            };
            entry.setState(state);
            if tag >= 0 {
                let hue = theme::current().tab_hue(tag as u8);
                entry.setImage(Some(&swatch(hue)));
            }
        }
    }
}

/// Scrolling moves rows under a still pointer: recompute hover when the clip view scrolls.
fn observe_scrolling(
    scroll: &NSScrollView,
    controller: &Retained<SidebarController>,
) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let clip = scroll.contentView();
    clip.setPostsBoundsChangedNotifications(true);
    let controller = controller.clone();
    let handler = block2::RcBlock::new(move |_notification: std::ptr::NonNull<NSNotification>| {
        controller.refresh_hover_from_mouse();
    });
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the block only touches the controller, which it retains.
    unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSViewBoundsDidChangeNotification),
            Some(&clip),
            None,
            &handler,
        )
    }
}
