//! Small themed controls: `IconButton` (SPEC §3.7.5a/c/e) and `StatusView` (§3.7.5d).

use crate::theme::{self, Rgba};
use objc2::rc::Retained;
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::*;
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::*;
use objc2_quartz_core::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Run `f` inside a CATransaction with the given duration (0 if Reduce Motion is on).
pub fn animated(secs: f64, f: impl FnOnce()) {
    CATransaction::begin();
    let duration = if reduce_motion() { 0.0 } else { secs };
    CATransaction::setAnimationDuration(duration);
    f();
    CATransaction::commit();
}

/// Run `f` with implicit animations disabled.
pub fn instant(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}

/// Which fill the circle behind an icon uses while hovered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HoverFill {
    Hover,
    Pressed,
}

/// Look of an `IconButton`: an SF Symbol in a circular hit area.
#[derive(Clone, Copy)]
pub struct IconSpec {
    pub symbol: &'static str,
    pub point_size: f64,
    pub diameter: f64,
    pub hover_fill: HoverFill,
}

pub struct IconIvars {
    image: Retained<NSImageView>,
    bg: Retained<CALayer>,
    hover_fill: HoverFill,
    hover: Cell<bool>,
    pressed: Cell<bool>,
    callback: RefCell<Option<Rc<dyn Fn()>>>,
}

define_class!(
    // SAFETY: NSView subclass without Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeIconButton"]
    #[ivars = IconIvars]
    pub struct IconButton;

    impl IconButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.layout_layers();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.set_hover(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().pressed.set(false);
            self.set_hover(false);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.ivars().pressed.set(true);
            self.refresh_fill(false);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let was_pressed = self.ivars().pressed.replace(false);
            self.refresh_fill(true);
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            if was_pressed && NSPointInRect(point, self.bounds()) {
                self.fire();
            }
        }
    }

    unsafe impl NSObjectProtocol for IconButton {}
);

impl IconButton {
    pub fn new(
        mtm: MainThreadMarker,
        spec: &IconSpec,
        on_click: impl Fn() + 'static,
    ) -> Retained<IconButton> {
        let frame = rect(0.0, 0.0, spec.diameter, spec.diameter);
        let image = NSImageView::initWithFrame(NSImageView::alloc(mtm), frame);
        // SAFETY: reading an AppKit weight constant.
        let weight = unsafe { NSFontWeightRegular };
        let config = NSImageSymbolConfiguration::configurationWithPointSize_weight_scale(
            spec.point_size,
            weight,
            NSImageSymbolScale::Medium,
        );
        let symbol = NSString::from_str(spec.symbol);
        if let Some(img) =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&symbol, None)
        {
            image.setImage(img.imageWithSymbolConfiguration(&config).as_deref());
        }
        image.setImageScaling(NSImageScaling::ScaleNone);
        image.setImageAlignment(NSImageAlignment::AlignCenter);

        let ivars = IconIvars {
            image: image.clone(),
            bg: CALayer::new(),
            hover_fill: spec.hover_fill,
            hover: Cell::new(false),
            pressed: Cell::new(false),
            callback: RefCell::new(Some(Rc::new(on_click))),
        };
        let this = mtm.alloc::<IconButton>().set_ivars(ivars);
        // SAFETY: NSView designated initialiser.
        let view: Retained<IconButton> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.addSublayer(&view.ivars().bg);
        }
        view.addSubview(&image);
        view.track_hover();
        view.layout_layers();
        view.refresh_theme();
        view
    }

    fn track_hover(&self) {
        // SAFETY: owner is the view, which implements mouseEntered:/mouseExited:.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(self),
                None,
            )
        };
        self.addTrackingArea(&area);
    }

    fn fire(&self) {
        let callback = self.ivars().callback.borrow().clone();
        if let Some(callback) = callback {
            callback();
        }
    }

    fn layout_layers(&self) {
        let bounds = self.bounds();
        instant(|| {
            let bg = &self.ivars().bg;
            bg.setFrame(bounds);
            bg.setCornerRadius(bounds.size.width.min(bounds.size.height) / 2.0);
            self.ivars().image.setFrame(bounds);
        });
    }

    fn set_hover(&self, hover: bool) {
        self.ivars().hover.set(hover);
        self.refresh_fill(true);
        self.refresh_tint();
    }

    fn refresh_fill(&self, animate: bool) {
        let theme = theme::current();
        let ivars = self.ivars();
        let hover_fill = match ivars.hover_fill {
            HoverFill::Hover => theme.fill_hover,
            HoverFill::Pressed => theme.fill_pressed,
        };
        let fill = if ivars.pressed.get() {
            theme.fill_pressed
        } else if ivars.hover.get() {
            hover_fill
        } else {
            Rgba::CLEAR
        };
        let color = fill.cg();
        if animate {
            animated(theme::FADE_SECS, || {
                ivars.bg.setBackgroundColor(Some(&color))
            });
        } else {
            instant(|| ivars.bg.setBackgroundColor(Some(&color)));
        }
    }

    fn refresh_tint(&self) {
        let theme = theme::current();
        let tint = if self.ivars().hover.get() {
            theme.text_strong
        } else {
            theme.text_muted
        };
        self.ivars().image.setContentTintColor(Some(&tint.ns()));
    }

    /// Drop any hover/pressed state (rows are reused, and the mouse may have left unnoticed).
    pub fn reset_interaction(&self) {
        let ivars = self.ivars();
        ivars.hover.set(false);
        ivars.pressed.set(false);
        self.refresh_fill(false);
        self.refresh_tint();
    }

    pub fn refresh_theme(&self) {
        self.refresh_fill(false);
        self.refresh_tint();
    }
}

// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusKind {
    Working,
    Attention,
    Done,
    Bell,
    Error,
}

pub struct StatusIvars {
    dot: Retained<CALayer>,
    ring: Retained<CAShapeLayer>,
    kind: Cell<Option<StatusKind>>,
    /// Drawn on an agent mark (SPEC §3.7.5d): a ring around it while working, a badge on its
    /// corner otherwise, instead of a dot in a slot of its own.
    on_mark: Cell<bool>,
}

define_class!(
    // SAFETY: NSView subclass without Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeStatusView"]
    #[ivars = StatusIvars]
    pub struct StatusView;

    impl StatusView {
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.center_layers();
        }
    }

    unsafe impl NSObjectProtocol for StatusView {}
);

/// Gap, in radians, left open in the working ring.
const RING_GAP: f64 = std::f64::consts::FRAC_PI_2;

fn build_ring_path(diameter: f64) -> objc2_core_foundation::CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let radius = (diameter - theme::RING_STROKE) / 2.0;
    let center = diameter / 2.0;
    let sweep = std::f64::consts::TAU - RING_GAP;
    // SAFETY: valid path and null transform; an arc inside the layer bounds.
    unsafe {
        CGMutablePath::add_arc(
            Some(&path),
            std::ptr::null(),
            center,
            center,
            radius,
            0.0,
            sweep,
            false,
        );
    }
    path
}

impl StatusView {
    pub fn new(mtm: MainThreadMarker) -> Retained<StatusView> {
        let slot = theme::TRAILING_SLOT;
        let dot = CALayer::new();
        let ring = CAShapeLayer::new();
        let ivars = StatusIvars {
            dot: dot.clone(),
            ring: ring.clone(),
            kind: Cell::new(None),
            on_mark: Cell::new(false),
        };
        let this = mtm.alloc::<StatusView>().set_ivars(ivars);
        // SAFETY: NSView designated initialiser.
        let view: Retained<StatusView> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, slot, slot)] };
        view.setWantsLayer(true);
        let layer = view.layer().expect("layer-backed");

        dot.setBounds(rect(0.0, 0.0, theme::DOT, theme::DOT));
        dot.setCornerRadius(theme::DOT / 2.0);
        dot.setOpacity(0.0);
        layer.addSublayer(&dot);

        ring.setBounds(rect(0.0, 0.0, theme::DOT, theme::DOT));
        ring.setFillColor(None);
        ring.setLineWidth(theme::RING_STROKE);
        // SAFETY: reading a Core Animation constant.
        ring.setLineCap(unsafe { kCALineCapRound });
        ring.setPath(Some(&build_ring_path(theme::DOT)));
        ring.setOpacity(0.0);
        layer.addSublayer(&ring);
        view.center_layers();
        view
    }

    /// Draw on a mark instead of in a slot of its own (SPEC §3.7.5d): the view is sized to the
    /// ring that surrounds the mark, and the badge sits on the mark's top-right corner.
    pub fn place_on_mark(&self) {
        let ivars = self.ivars();
        ivars.on_mark.set(true);
        instant(|| {
            ivars
                .ring
                .setBounds(rect(0.0, 0.0, theme::MARK_RING, theme::MARK_RING));
            ivars.ring.setPath(Some(&build_ring_path(theme::MARK_RING)));
        });
        self.center_layers();
    }

    fn center_layers(&self) {
        let bounds = self.bounds();
        let center = NSPoint::new(bounds.size.width / 2.0, bounds.size.height / 2.0);
        let badge = if self.ivars().on_mark.get() {
            NSPoint::new(
                center.x + theme::MARK_BADGE_OFFSET,
                center.y + theme::MARK_BADGE_OFFSET,
            )
        } else {
            center
        };
        instant(|| {
            self.ivars().dot.setPosition(badge);
            self.ivars().ring.setPosition(center);
        });
    }

    fn color_for(kind: StatusKind) -> Rgba {
        let theme = theme::current();
        match kind {
            StatusKind::Working => theme.status_working,
            StatusKind::Attention => theme.status_attention,
            StatusKind::Done => theme.status_done,
            StatusKind::Bell => theme.status_bell,
            StatusKind::Error => theme.status_error,
        }
    }

    /// Show a glyph (or nothing). Also re-applies colours, so a theme change is picked up.
    pub fn set_kind(&self, kind: Option<StatusKind>) {
        let ivars = self.ivars();
        let previous = ivars.kind.replace(kind);
        let spinning = kind == Some(StatusKind::Working) && !reduce_motion();
        let dot_visible = kind.is_some() && !spinning;
        let fade = if previous == kind {
            0.0
        } else {
            theme::STATUS_FADE_SECS
        };
        animated(fade, || {
            ivars.dot.setOpacity(if dot_visible { 1.0 } else { 0.0 });
            ivars.ring.setOpacity(if spinning { 1.0 } else { 0.0 });
        });
        if let Some(kind) = kind {
            let color = Self::color_for(kind).cg();
            instant(|| {
                ivars.dot.setBackgroundColor(Some(&color));
                ivars.ring.setStrokeColor(Some(&color));
            });
        }
        self.update_spin(spinning);
    }

    /// Core Animation drives the spinner; nothing runs on the main thread (SPEC §11.2b).
    fn update_spin(&self, spinning: bool) {
        let ring = &self.ivars().ring;
        let key = NSString::from_str("spin");
        if !spinning {
            ring.removeAnimationForKey(&key);
            return;
        }
        // SAFETY: plain Core Animation query.
        if unsafe { ring.animationForKey(&key) }.is_some() {
            return;
        }
        let path = NSString::from_str("transform.rotation.z");
        let animation = CABasicAnimation::animationWithKeyPath(Some(&path));
        // SAFETY: NSNumber values are valid animation endpoints for this key path.
        unsafe {
            animation.setFromValue(Some(&NSNumber::new_f64(0.0)));
            animation.setToValue(Some(&NSNumber::new_f64(-std::f64::consts::TAU)));
        }
        animation.setDuration(theme::SPINNER_SECS);
        animation.setRepeatCount(f32::INFINITY);
        ring.addAnimation_forKey(&animation, Some(&key));
    }
}
