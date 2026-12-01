//! The sub-agent guide (SPEC §3.9.4): one device-pixel hairline behind the rows, built from
//! [`layout::Guide`] by a shape layer. It is the only line in the app; root rows never draw one.
//! When the tree changes, the old shape cross-fades into the new one over the row animation.

use super::layout::{Guide, SidebarLayout};
use crate::theme::{self, Rgba};
use crate::widgets::{animated, instant, reduce_motion};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::*;
use objc2_quartz_core::*;
use std::cell::RefCell;

/// Control-point factor for a quarter ellipse approximated with one cubic curve.
const CURVE_K: f64 = 0.5523;

pub struct GuideIvars {
    line: Retained<CAShapeLayer>,
    /// Shows the previous shape while a change cross-fades (SPEC §3.7.6).
    ghost: Retained<CAShapeLayer>,
    /// The guides last drawn, in list coordinates.
    guides: RefCell<Vec<Guide>>,
    /// The hairline between the pinned group and the rest (SPEC §3.17.2).
    divider: RefCell<Option<f64>>,
}

define_class!(
    // SAFETY: NSView subclass without Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeGuideView"]
    #[ivars = GuideIvars]
    pub struct GuideView;

    impl GuideView {
        /// The guide never takes events: hover, clicks and drags reach the rows.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.layout_layers();
            let path = self.path(
                &self.ivars().guides.borrow(),
                *self.ivars().divider.borrow(),
            );
            self.redraw(&path);
        }
    }

    unsafe impl NSObjectProtocol for GuideView {}
);

/// A one-device-pixel shape layer stroked in the guide colour.
fn make_layer() -> Retained<CAShapeLayer> {
    let layer = CAShapeLayer::new();
    layer.setFillColor(None);
    // SAFETY: reading a Core Animation constant.
    layer.setLineCap(unsafe { kCALineCapButt });
    // SAFETY: reading a Core Animation constant.
    layer.setLineJoin(unsafe { kCALineJoinRound });
    layer.setStrokeColor(Some(&Rgba::CLEAR.cg()));
    layer.setOpacity(0.0);
    layer
}

impl GuideView {
    pub fn new(mtm: MainThreadMarker) -> Retained<GuideView> {
        let line = make_layer();
        let ghost = make_layer();
        let ivars = GuideIvars {
            line: line.clone(),
            ghost: ghost.clone(),
            guides: RefCell::new(Vec::new()),
            divider: RefCell::new(None),
        };
        let this = mtm.alloc::<GuideView>().set_ivars(ivars);
        // SAFETY: NSView designated initialiser.
        let view: Retained<GuideView> =
            unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        view.setWantsLayer(true);
        let layer = view.layer().expect("layer-backed");
        layer.addSublayer(&line);
        layer.addSublayer(&ghost);
        view
    }

    /// The backing scale factor, for device-pixel alignment (2 on Retina displays).
    fn scale(&self) -> f64 {
        self.window()
            .map_or(2.0, |window| window.backingScaleFactor())
    }

    fn layout_layers(&self) {
        let bounds = self.bounds();
        let scale = self.scale();
        instant(|| {
            let width = 1.0 / scale;
            for layer in [&self.ivars().line, &self.ivars().ghost] {
                layer.setFrame(bounds);
                layer.setLineWidth(width);
            }
        });
    }

    /// Whether a pinned-group divider is drawn (the input driver's `expect-divider`).
    #[cfg(debug_assertions)]
    pub fn has_divider(&self) -> bool {
        self.ivars().divider.borrow().is_some()
    }

    /// Stroke colour follows the theme (`line.guide`).
    pub fn refresh_theme(&self) {
        let color = theme::current().line_guide.cg();
        instant(|| {
            self.ivars().line.setStrokeColor(Some(&color));
            self.ivars().ghost.setStrokeColor(Some(&color));
        });
    }

    /// Draw the guides and the pinned-group divider of `layout`. With `animate` (a change to
    /// the tree, not a rebuild) and unless Reduce Motion is on, the previous shape
    /// cross-fades into the new one over the row animation (SPEC §3.9.4). An empty shape is
    /// nothing.
    pub fn set_layout(&self, layout: &SidebarLayout, animate: bool) {
        let previous = std::mem::replace(
            &mut *self.ivars().guides.borrow_mut(),
            layout.guides.clone(),
        );
        let had_divider = self.ivars().divider.replace(layout.divider).is_some();
        self.layout_layers();
        let animate = animate && (!previous.is_empty() || had_divider) && !reduce_motion();
        let current = self.path(
            &self.ivars().guides.borrow(),
            *self.ivars().divider.borrow(),
        );
        if !animate {
            self.redraw(&current);
            return;
        }
        let old = self.path(&previous, None);
        instant(|| {
            self.ivars().ghost.setPath(Some(&old));
            self.ivars().line.setPath(Some(&current));
            self.ivars().ghost.setOpacity(1.0);
            self.ivars().line.setOpacity(0.0);
        });
        animated(theme::LIST_SECS, || {
            self.ivars().ghost.setOpacity(0.0);
            self.ivars().line.setOpacity(1.0);
        });
    }

    /// Show `path` at once, hiding the cross-fade layer.
    fn redraw(&self, path: &CGMutablePath) {
        instant(|| {
            self.ivars().line.setPath(Some(path));
            self.ivars().line.setOpacity(1.0);
            self.ivars().ghost.setOpacity(0.0);
        });
    }

    /// The guides and the divider as one path in this view's (y-up) coordinates, snapped to
    /// device pixels so a hairline stays crisp: a 1-device-pixel stroke centred half a pixel
    /// in from the coordinate.
    fn path(&self, guides: &[Guide], divider: Option<f64>) -> CFRetained<CGMutablePath> {
        let height = self.bounds().size.height;
        let scale = self.scale();
        let snap = |value: f64| (value * scale).round() / scale;
        let half = 0.5 / scale;
        let stroke_y = |y: f64| height - (snap(y) + half);
        let path = CGMutablePath::new();
        self.add_divider(&path, divider, &snap, stroke_y);
        for guide in guides {
            let x = snap(guide.x) + half;
            let Some(last) = guide.elbows.last() else {
                continue;
            };
            let radius = last.radius;
            let bottom = height - snap(last.y) + radius;
            // SAFETY: valid path and null transform.
            unsafe {
                CGMutablePath::move_to_point(
                    Some(&path),
                    std::ptr::null(),
                    x,
                    height - snap(guide.top),
                );
            }
            // SAFETY: valid path and null transform.
            unsafe {
                CGMutablePath::add_line_to_point(Some(&path), std::ptr::null(), x, bottom);
            }
            for elbow in &guide.elbows {
                let horizontal = elbow.radius.min(elbow.end_x - guide.x);
                let start_y = height - snap(elbow.y) + radius;
                let end_y = stroke_y(elbow.y);
                // SAFETY: valid path and null transform.
                unsafe {
                    CGMutablePath::move_to_point(Some(&path), std::ptr::null(), x, start_y);
                    CGMutablePath::add_curve_to_point(
                        Some(&path),
                        std::ptr::null(),
                        x,
                        start_y - CURVE_K * radius,
                        elbow.end_x - CURVE_K * horizontal,
                        end_y,
                        elbow.end_x,
                        end_y,
                    );
                }
            }
        }
        path
    }

    /// One hairline across the row pills, in the gap between the two groups.
    fn add_divider(
        &self,
        path: &CGMutablePath,
        divider: Option<f64>,
        snap: &impl Fn(f64) -> f64,
        stroke_y: impl Fn(f64) -> f64,
    ) {
        let Some(divider) = divider else {
            return;
        };
        let from = snap(theme::ROW_INSET_X);
        let to = snap(self.bounds().size.width - theme::ROW_INSET_X);
        // SAFETY: valid path and null transform.
        unsafe {
            CGMutablePath::move_to_point(Some(path), std::ptr::null(), from, stroke_y(divider));
            CGMutablePath::add_line_to_point(Some(path), std::ptr::null(), to, stroke_y(divider));
        }
    }
}
