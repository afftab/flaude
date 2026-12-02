//! Vector agent marks (SPEC §3.8.2): each known agent's mark is pure path data in the unit
//! square (origin bottom-left, y up), rendered into an image by [`image`] at the row's mark
//! colour.
//!
//! Every mark is filled even-odd, so overlapping loops cut holes: the Codex knot and the
//! OpenCode frame need that, and for the simple polygons even-odd is the same as non-zero.
//! The data is what the tests measure: bounds, closure, ink and distinctness. No font, no
//! SF Symbol and no per-agent colour is involved.

use crate::theme::Rgba;
use flaude_proto::AgentKind;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::*;

/// One path command of a mark, in the unit square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move(f64, f64),
    Line(f64, f64),
    /// A cubic Bézier: control point 1, control point 2, then the end point.
    Curve(f64, f64, f64, f64, f64, f64),
    Close,
}

/// How a mark's overlapping subpaths combine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Winding {
    EvenOdd,
}

/// One agent's mark: pure data, no AppKit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub winding: Winding,
    pub commands: &'static [Cmd],
}

/// The mark of `kind`; `None` for a plain shell, whose `❯` stays a text glyph.
pub fn mark(kind: AgentKind) -> Option<Mark> {
    let commands = match kind {
        AgentKind::Shell => return None,
        AgentKind::Claude => CLAUDE,
        AgentKind::Codex => CODEX,
        AgentKind::Gemini => GEMINI,
        AgentKind::OpenCode => OPENCODE,
        AgentKind::Aider => AIDER,
        AgentKind::Amp => AMP,
        AgentKind::PrimeAgent => PRIME_AGENT,
        AgentKind::Other => OTHER,
    };
    Some(Mark {
        winding: Winding::EvenOdd,
        commands,
    })
}

/// The Claude starburst: twelve slightly uneven rays, rounded at the tips, solid fill.
const CLAUDE: &[Cmd] = &[
    Cmd::Move(0.664, 0.456),
    Cmd::Line(0.841, 0.466),
    Cmd::Curve(0.94, 0.489, 0.94, 0.511, 0.841, 0.534),
    Cmd::Line(0.664, 0.544),
    Cmd::Line(0.654, 0.544),
    Cmd::Line(0.788, 0.637),
    Cmd::Curve(0.856, 0.703, 0.845, 0.721, 0.755, 0.691),
    Cmd::Line(0.611, 0.615),
    Cmd::Line(0.629, 0.625),
    Cmd::Line(0.711, 0.784),
    Cmd::Curve(0.743, 0.883, 0.723, 0.895, 0.65, 0.82),
    Cmd::Line(0.549, 0.673),
    Cmd::Line(0.539, 0.665),
    Cmd::Line(0.523, 0.828),
    Cmd::Curve(0.498, 0.923, 0.476, 0.922, 0.457, 0.827),
    Cmd::Line(0.451, 0.663),
    Cmd::Line(0.462, 0.655),
    Cmd::Line(0.359, 0.831),
    Cmd::Curve(0.287, 0.911, 0.266, 0.899, 0.296, 0.797),
    Cmd::Line(0.389, 0.615),
    Cmd::Line(0.371, 0.626),
    Cmd::Line(0.236, 0.686),
    Cmd::Curve(0.145, 0.713, 0.134, 0.694, 0.205, 0.63),
    Cmd::Line(0.326, 0.545),
    Cmd::Line(0.337, 0.549),
    Cmd::Line(0.153, 0.545),
    Cmd::Curve(0.0513, 0.525, 0.0506, 0.502, 0.151, 0.476),
    Cmd::Line(0.335, 0.461),
    Cmd::Line(0.346, 0.456),
    Cmd::Line(0.215, 0.365),
    Cmd::Curve(0.148, 0.299, 0.159, 0.281, 0.248, 0.311),
    Cmd::Line(0.389, 0.385),
    Cmd::Line(0.373, 0.373),
    Cmd::Line(0.292, 0.21),
    Cmd::Curve(0.261, 0.109, 0.281, 0.0974, 0.353, 0.175),
    Cmd::Line(0.453, 0.326),
    Cmd::Line(0.453, 0.337),
    Cmd::Line(0.46, 0.17),
    Cmd::Curve(0.48, 0.0731, 0.503, 0.0726, 0.527, 0.168),
    Cmd::Line(0.541, 0.335),
    Cmd::Line(0.545, 0.347),
    Cmd::Line(0.649, 0.191),
    Cmd::Curve(0.72, 0.118, 0.739, 0.13, 0.707, 0.227),
    Cmd::Line(0.616, 0.39),
    Cmd::Line(0.626, 0.371),
    Cmd::Line(0.763, 0.307),
    Cmd::Curve(0.855, 0.278, 0.866, 0.297, 0.796, 0.363),
    Cmd::Line(0.673, 0.452),
    Cmd::Close,
];

/// The Codex knot: six overlapping rounded loops around the centre; even-odd leaves the
/// overlaps open, so it reads as a woven blossom.
const CODEX: &[Cmd] = &[
    Cmd::Move(0.98, 0.5),
    Cmd::Curve(0.98, 0.649, 0.859, 0.77, 0.71, 0.77),
    Cmd::Curve(0.561, 0.77, 0.44, 0.649, 0.44, 0.5),
    Cmd::Curve(0.44, 0.351, 0.561, 0.23, 0.71, 0.23),
    Cmd::Curve(0.859, 0.23, 0.98, 0.351, 0.98, 0.5),
    Cmd::Close,
    Cmd::Move(0.875, 0.682),
    Cmd::Curve(0.875, 0.831, 0.754, 0.952, 0.605, 0.952),
    Cmd::Curve(0.456, 0.952, 0.335, 0.831, 0.335, 0.682),
    Cmd::Curve(0.335, 0.533, 0.456, 0.412, 0.605, 0.412),
    Cmd::Curve(0.754, 0.412, 0.875, 0.533, 0.875, 0.682),
    Cmd::Close,
    Cmd::Move(0.665, 0.682),
    Cmd::Curve(0.665, 0.831, 0.544, 0.952, 0.395, 0.952),
    Cmd::Curve(0.246, 0.952, 0.125, 0.831, 0.125, 0.682),
    Cmd::Curve(0.125, 0.533, 0.246, 0.412, 0.395, 0.412),
    Cmd::Curve(0.544, 0.412, 0.665, 0.533, 0.665, 0.682),
    Cmd::Close,
    Cmd::Move(0.56, 0.5),
    Cmd::Curve(0.56, 0.649, 0.439, 0.77, 0.29, 0.77),
    Cmd::Curve(0.141, 0.77, 0.02, 0.649, 0.02, 0.5),
    Cmd::Curve(0.02, 0.351, 0.141, 0.23, 0.29, 0.23),
    Cmd::Curve(0.439, 0.23, 0.56, 0.351, 0.56, 0.5),
    Cmd::Close,
    Cmd::Move(0.665, 0.32),
    Cmd::Curve(0.665, 0.467, 0.544, 0.588, 0.395, 0.588),
    Cmd::Curve(0.246, 0.588, 0.125, 0.467, 0.125, 0.32),
    Cmd::Curve(0.125, 0.169, 0.246, 0.0481, 0.395, 0.0481),
    Cmd::Curve(0.544, 0.0481, 0.665, 0.169, 0.665, 0.32),
    Cmd::Close,
    Cmd::Move(0.875, 0.32),
    Cmd::Curve(0.875, 0.467, 0.754, 0.588, 0.605, 0.588),
    Cmd::Curve(0.456, 0.588, 0.335, 0.467, 0.335, 0.32),
    Cmd::Curve(0.335, 0.169, 0.456, 0.0481, 0.605, 0.0481),
    Cmd::Curve(0.754, 0.0481, 0.875, 0.169, 0.875, 0.32),
    Cmd::Close,
];

/// The Gemini sparkle: a four-pointed concave star with curved sides.
const GEMINI: &[Cmd] = &[
    Cmd::Move(0.5, 0.98),
    Cmd::Curve(0.54, 0.7, 0.7, 0.54, 0.98, 0.5),
    Cmd::Curve(0.7, 0.46, 0.54, 0.3, 0.5, 0.02),
    Cmd::Curve(0.46, 0.3, 0.3, 0.46, 0.02, 0.5),
    Cmd::Curve(0.3, 0.54, 0.46, 0.7, 0.5, 0.98),
    Cmd::Close,
];

/// The OpenCode terminal block: a rounded square frame with a solid square inside it.
const OPENCODE: &[Cmd] = &[
    Cmd::Move(0.2, 0.04),
    Cmd::Line(0.8, 0.04),
    Cmd::Curve(0.888, 0.04, 0.96, 0.112, 0.96, 0.2),
    Cmd::Line(0.96, 0.8),
    Cmd::Curve(0.96, 0.888, 0.888, 0.96, 0.8, 0.96),
    Cmd::Line(0.2, 0.96),
    Cmd::Curve(0.112, 0.96, 0.04, 0.888, 0.04, 0.8),
    Cmd::Line(0.04, 0.2),
    Cmd::Curve(0.04, 0.112, 0.112, 0.04, 0.2, 0.04),
    Cmd::Close,
    Cmd::Move(0.3, 0.2),
    Cmd::Line(0.7, 0.2),
    Cmd::Curve(0.755, 0.2, 0.8, 0.245, 0.8, 0.3),
    Cmd::Line(0.8, 0.7),
    Cmd::Curve(0.8, 0.755, 0.755, 0.8, 0.7, 0.8),
    Cmd::Line(0.3, 0.8),
    Cmd::Curve(0.245, 0.8, 0.2, 0.755, 0.2, 0.7),
    Cmd::Line(0.2, 0.3),
    Cmd::Curve(0.2, 0.245, 0.245, 0.2, 0.3, 0.2),
    Cmd::Close,
    Cmd::Move(0.41, 0.36),
    Cmd::Line(0.59, 0.36),
    Cmd::Curve(0.618, 0.36, 0.64, 0.382, 0.64, 0.41),
    Cmd::Line(0.64, 0.59),
    Cmd::Curve(0.64, 0.618, 0.618, 0.64, 0.59, 0.64),
    Cmd::Line(0.41, 0.64),
    Cmd::Curve(0.382, 0.64, 0.36, 0.618, 0.36, 0.59),
    Cmd::Line(0.36, 0.41),
    Cmd::Curve(0.36, 0.382, 0.382, 0.36, 0.41, 0.36),
    Cmd::Close,
];

/// The Aider prompt: a heavy chevron over a short bar (heavier than the shell `❯`, and with
/// the bar underneath).
const AIDER: &[Cmd] = &[
    Cmd::Move(0.14, 0.82),
    Cmd::Line(0.72, 0.56),
    Cmd::Line(0.72, 0.44),
    Cmd::Line(0.14, 0.18),
    Cmd::Line(0.14, 0.3),
    Cmd::Line(0.5, 0.5),
    Cmd::Line(0.14, 0.7),
    Cmd::Close,
    Cmd::Move(0.18, 0.06),
    Cmd::Line(0.82, 0.06),
    Cmd::Curve(0.842, 0.06, 0.86, 0.0779, 0.86, 0.1),
    Cmd::Line(0.86, 0.12),
    Cmd::Curve(0.86, 0.142, 0.842, 0.16, 0.82, 0.16),
    Cmd::Line(0.18, 0.16),
    Cmd::Curve(0.158, 0.16, 0.14, 0.142, 0.14, 0.12),
    Cmd::Line(0.14, 0.1),
    Cmd::Curve(0.14, 0.0779, 0.158, 0.06, 0.18, 0.06),
    Cmd::Close,
];

/// The Amp bolt.
const AMP: &[Cmd] = &[
    Cmd::Move(0.02, 0.98),
    Cmd::Line(0.56, 0.98),
    Cmd::Line(0.44, 0.58),
    Cmd::Line(0.74, 0.58),
    Cmd::Line(0.26, 0.02),
    Cmd::Line(0.38, 0.44),
    Cmd::Line(0.02, 0.44),
    Cmd::Close,
];

/// The Prime Agent mark: a double prime (two downward-tapering, slightly slanted wedges).
const PRIME_AGENT: &[Cmd] = &[
    Cmd::Move(0.14, 0.96),
    Cmd::Line(0.42, 0.96),
    Cmd::Line(0.24, 0.04),
    Cmd::Line(0.16, 0.04),
    Cmd::Close,
    Cmd::Move(0.58, 0.96),
    Cmd::Line(0.86, 0.96),
    Cmd::Line(0.68, 0.04),
    Cmd::Line(0.6, 0.04),
    Cmd::Close,
];

/// The generic diamond of an unknown agent.
const OTHER: &[Cmd] = &[
    Cmd::Move(0.5, 0.98),
    Cmd::Line(0.96, 0.5),
    Cmd::Line(0.5, 0.02),
    Cmd::Line(0.04, 0.5),
    Cmd::Close,
];

/// `kind`'s mark as an image of `size` points drawn in `color`, or `None` for a shell.
/// The mark is rasterised into a `scale`x bitmap right away (not lazily): a
/// drawing-handler image never fired its handler through the icon view, and
/// `lockFocus` is deprecated. `scale` is the target screen's backing scale factor
/// (crisp on Retina).
pub fn image(kind: AgentKind, color: Rgba, size: f64, scale: f64) -> Option<Retained<NSImage>> {
    let mark = mark(kind)?;
    let pixels = (size * scale).round().max(1.0) as isize;
    // SAFETY: null planes make AppKit allocate the bitmap buffer itself; the other
    // arguments are plain values (8 bits, RGBA, not planar, device RGB).
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            pixels,
            pixels,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
        .expect("bitmap rep")
    };
    rep.setSize(NSSize::new(size, size));
    let context =
        NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).expect("bitmap context");
    let previous = NSGraphicsContext::currentContext();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let path = mark_path(mark, NSPoint::ZERO, size);
    color.ns().setFill();
    path.fill();
    NSGraphicsContext::setCurrentContext(previous.as_deref());
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(size, size));
    image.addRepresentation(&rep);
    Some(image)
}

/// `mark` scaled to `size` points, its unit square's bottom-left corner at `origin`.
fn mark_path(mark: Mark, origin: NSPoint, size: f64) -> Retained<NSBezierPath> {
    let path = NSBezierPath::bezierPath();
    for command in mark.commands {
        match *command {
            Cmd::Move(x, y) => path.moveToPoint(unit(origin, size, x, y)),
            Cmd::Line(x, y) => path.lineToPoint(unit(origin, size, x, y)),
            Cmd::Curve(x1, y1, x2, y2, x, y) => path.curveToPoint_controlPoint1_controlPoint2(
                unit(origin, size, x, y),
                unit(origin, size, x1, y1),
                unit(origin, size, x2, y2),
            ),
            Cmd::Close => path.closePath(),
        }
    }
    path.setWindingRule(winding_rule(mark.winding));
    path
}

fn winding_rule(winding: Winding) -> NSWindingRule {
    match winding {
        Winding::EvenOdd => NSWindingRule::EvenOdd,
    }
}

fn unit(origin: NSPoint, size: f64, x: f64, y: f64) -> NSPoint {
    NSPoint::new(origin.x + x * size, origin.y + y * size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [AgentKind; 8] = [
        AgentKind::Claude,
        AgentKind::Codex,
        AgentKind::Gemini,
        AgentKind::OpenCode,
        AgentKind::Aider,
        AgentKind::Amp,
        AgentKind::PrimeAgent,
        AgentKind::Other,
    ];

    /// The mark as polygons, each cubic flattened to 32 segments.
    fn flatten(mark: Mark) -> Vec<Vec<(f64, f64)>> {
        let mut polys: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut current: Vec<(f64, f64)> = Vec::new();
        let mut at = (0.0, 0.0);
        let mut start = (0.0, 0.0);
        for command in mark.commands {
            if matches!(command, Cmd::Move(..) | Cmd::Close) && !current.is_empty() {
                polys.push(std::mem::take(&mut current));
            }
            apply(command, &mut current, &mut at, &mut start);
        }
        if !current.is_empty() {
            polys.push(current);
        }
        polys
    }

    /// Append one command's points to the path: `Move` and `Close` start a fresh subpath
    /// (already flushed by the caller), `Curve` flattens to 32 segments.
    fn apply(
        command: &Cmd,
        current: &mut Vec<(f64, f64)>,
        at: &mut (f64, f64),
        start: &mut (f64, f64),
    ) {
        match *command {
            Cmd::Move(x, y) => {
                *at = (x, y);
                *start = *at;
                current.push(*at);
            }
            Cmd::Line(x, y) => {
                *at = (x, y);
                current.push(*at);
            }
            Cmd::Curve(x1, y1, x2, y2, x, y) => {
                let end = (x, y);
                for step in 1..=32 {
                    let t = f64::from(step) / 32.0;
                    current.push(bezier(*at, (x1, y1), (x2, y2), end, t));
                }
                *at = end;
            }
            Cmd::Close => *at = *start,
        }
    }

    /// The point at `t` on the cubic through `at`, with controls `c1` and `c2`, ending `end`.
    fn bezier(
        at: (f64, f64),
        c1: (f64, f64),
        c2: (f64, f64),
        end: (f64, f64),
        t: f64,
    ) -> (f64, f64) {
        let mt = 1.0 - t;
        let px = mt * mt * mt * at.0
            + 3.0 * mt * mt * t * c1.0
            + 3.0 * mt * t * t * c2.0
            + t * t * t * end.0;
        let py = mt * mt * mt * at.1
            + 3.0 * mt * mt * t * c1.1
            + 3.0 * mt * t * t * c2.1
            + t * t * t * end.1;
        (px, py)
    }

    fn bounds(polys: &[Vec<(f64, f64)>]) -> (f64, f64, f64, f64) {
        let points: Vec<_> = polys.iter().flatten().collect();
        let min_x = points.iter().map(|p| p.0).fold(1.0, f64::min);
        let min_y = points.iter().map(|p| p.1).fold(1.0, f64::min);
        let max_x = points.iter().map(|p| p.0).fold(0.0, f64::max);
        let max_y = points.iter().map(|p| p.1).fold(0.0, f64::max);
        (min_x, min_y, max_x, max_y)
    }

    /// Even-odd filled area as a fraction of the unit square: a scanline over every edge.
    fn area(polys: &[Vec<(f64, f64)>]) -> f64 {
        let rows = 512;
        let mut total = 0.0;
        for row in 0..rows {
            let y = (row as f64 + 0.5) / rows as f64;
            let mut hits = crossings(polys, y);
            hits.sort_by(|x, other| x.total_cmp(other));
            total += hits.chunks(2).map(|pair| pair[1] - pair[0]).sum::<f64>();
        }
        total / rows as f64
    }

    /// X positions where the scanline `y` crosses a polygon edge, in traversal order.
    fn crossings(polys: &[Vec<(f64, f64)>], y: f64) -> Vec<f64> {
        polys
            .iter()
            .flat_map(|poly| crossings_in(poly, y))
            .collect()
    }

    /// The crossings of one polygon: where `y` passes between an edge's two y values.
    fn crossings_in(poly: &[(f64, f64)], y: f64) -> Vec<f64> {
        let mut found: Vec<f64> = Vec::new();
        for index in 0..poly.len() {
            let (a, b) = (poly[index], poly[(index + 1) % poly.len()]);
            if (a.1 <= y && y < b.1) || (b.1 <= y && y < a.1) {
                let t = (y - a.1) / (b.1 - a.1);
                found.push(a.0 + t * (b.0 - a.0));
            }
        }
        found
    }

    /// A `Move` after the first command must follow a `Close`: no implicit subpath breaks.
    fn assert_subpaths_are_explicit(kind: AgentKind, commands: &[Cmd]) {
        let mut after_close = false;
        for (index, command) in commands.iter().enumerate() {
            match command {
                Cmd::Move(..) if index > 0 => {
                    assert!(after_close, "{kind:?}: a subpath starts before Close")
                }
                Cmd::Close => after_close = true,
                _ => after_close = false,
            }
        }
    }

    #[test]
    fn every_mark_is_closed_and_non_empty() {
        for kind in KINDS {
            let mark = mark(kind).expect("every known agent has a mark");
            assert!(matches!(mark.commands.first(), Some(Cmd::Move(..))));
            assert!(matches!(mark.commands.last(), Some(Cmd::Close)));
            assert!(mark.commands.len() > 3, "{kind:?} has a path");
            assert_subpaths_are_explicit(kind, mark.commands);
            let polys = flatten(mark);
            assert!(
                polys.iter().all(|poly| poly.len() >= 3),
                "{kind:?}: every subpath has a shape"
            );
        }
    }

    #[test]
    fn every_mark_stays_inside_the_unit_square_with_a_margin() {
        for kind in KINDS {
            let (min_x, min_y, max_x, max_y) = bounds(&flatten(mark(kind).unwrap()));
            assert!(
                min_x >= 0.02 && min_y >= 0.02,
                "{kind:?}: {min_x:.3}, {min_y:.3}"
            );
            assert!(
                max_x <= 0.98 && max_y <= 0.98,
                "{kind:?}: {max_x:.3}, {max_y:.3}"
            );
        }
    }

    #[test]
    fn every_mark_fills_most_of_the_square() {
        for kind in KINDS {
            let (min_x, min_y, max_x, max_y) = bounds(&flatten(mark(kind).unwrap()));
            let width = max_x - min_x;
            let height = max_y - min_y;
            assert!(
                (0.70..=1.00).contains(&width) && (0.70..=1.00).contains(&height),
                "{kind:?}: {width:.3} x {height:.3}"
            );
        }
    }

    #[test]
    fn no_mark_is_much_heavier_than_another() {
        for kind in KINDS {
            let ink = area(&flatten(mark(kind).unwrap()));
            assert!(
                (0.18..=0.65).contains(&ink),
                "{kind:?}: ink {ink:.3} is outside 0.18..=0.65"
            );
        }
    }

    #[test]
    fn no_two_kinds_share_a_mark() {
        for (index, kind) in KINDS.iter().enumerate() {
            for other in &KINDS[index + 1..] {
                assert_ne!(mark(*kind), mark(*other), "{kind:?} and {other:?}");
            }
        }
    }

    #[test]
    fn only_the_shell_has_no_mark() {
        assert_eq!(mark(AgentKind::Shell), None);
        for kind in KINDS {
            assert!(mark(kind).is_some());
        }
    }
}
