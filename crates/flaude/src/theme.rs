//! Design tokens (SPEC §3.7). The only place colours, sizes and fonts are defined.
//!
//! Colour tokens are derived at runtime from the Ghostty config (`background`, `foreground`,
//! `palette`); the sidebar font follows the terminal's `font-family`. Everything is computed
//! once per config/appearance change and observers are notified so every view updates live.

use crate::tabs::HUE_COUNT;
use objc2::{Message, rc::Retained};
use objc2_app_kit::{NSColor, NSFont, NSFontWeightRegular};
use objc2_foundation::NSString;
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

// --- geometry (SPEC §3.7.4, points, 4 pt grid) ----------------------------------------

pub const SIDEBAR_WIDTH: f64 = 232.0;
pub const SIDEBAR_MIN_WIDTH: f64 = 168.0;
pub const SIDEBAR_MAX_WIDTH: f64 = 320.0;
/// Height of the traffic-light zone; the `+` button is centred on it.
pub const HEADER_HEIGHT: f64 = 44.0;
/// The first tab row starts here.
pub const CONTENT_TOP: f64 = 44.0;
/// The single left alignment axis: row text, the gear icon and the traffic lights.
pub const ALIGN_X: f64 = 20.0;
pub const ROW_INSET_X: f64 = 8.0;
pub const ROW_PAD_X: f64 = 12.0;
pub const ROW_HEIGHT: f64 = 40.0;
/// Height of a one-line row: a tab with nothing to say on a second line (SPEC §3.4.1), or any
/// tab while `sidebar.compact` is on or the path is hidden.
pub const ROW_HEIGHT_COMPACT: f64 = 30.0;
pub const ROW_GAP: f64 = 2.0;
pub const ROW_RADIUS: f64 = 7.0;
/// Title line height inside a row.
pub const TITLE_LINE: f64 = 16.0;
/// Path line height inside a row.
pub const PATH_LINE: f64 = 14.0;
/// Space above the title line inside a row (and below the path line).
pub const ROW_TEXT_TOP: f64 = (ROW_HEIGHT - TITLE_LINE - PATH_LINE) / 2.0;
/// Right side of a row: status dot at rest, close button on hover.
pub const TRAILING_SLOT: f64 = 16.0;
/// Width of the fixed agent-mark gutter at the start of every row (SPEC §3.8.2).
pub const GLYPH_SLOT: f64 = 14.0;
/// Gap between the agent mark and the row's title (SPEC §3.8.2).
pub const GLYPH_GAP: f64 = 6.0;
/// Optical size of a vector agent mark inside the 14 pt glyph slot (SPEC §3.8.2).
pub const MARK_SIZE: f64 = 12.0;
pub const DOT: f64 = 6.0;
/// Diameter of the working ring drawn around an agent mark (SPEC §3.7.5d).
pub const MARK_RING: f64 = 20.0;
/// How far the status badge sits from the mark's centre, towards its top-right corner.
pub const MARK_BADGE_OFFSET: f64 = 7.0;
pub const RING_STROKE: f64 = 1.25;
/// SF Symbols point sizes.
pub const ICON: f64 = 12.0;
pub const ICON_SMALL: f64 = 9.0;
/// Hit/hover circle behind header and footer icons.
pub const ICON_HIT: f64 = 24.0;
pub const FOOTER_HEIGHT: f64 = 40.0;
/// Width of the invisible, draggable divider hit area.
pub const DIVIDER_HIT: f64 = 6.0;
pub const POPOVER_RADIUS: f64 = 10.0;
pub const POPOVER_PAD_V: f64 = 8.0;
pub const POPOVER_PAD_H: f64 = 12.0;
/// Distance of floating pills from the terminal's edges.
pub const POPOVER_MARGIN: f64 = 16.0;
/// Horizontal distance between the traffic lights' left edges.
pub const TRAFFIC_LIGHT_SPACING: f64 = 20.0;

// --- nested rows (SPEC §3.9.4) ----------------------------------------------------------

/// Horizontal indent of a nested pill from the root pill's edge.
pub const NEST_INDENT: f64 = 22.0;
/// Left edge of a nested pill (`ROW_INSET_X + NEST_INDENT`); the guide's elbows end here.
pub const NEST_PILL_X: f64 = ROW_INSET_X + NEST_INDENT;
/// Padding inside a nested pill before the glyph slot.
pub const NEST_PAD_X: f64 = 8.0;
/// Height of the `+N more` row (one line). A sub-agent row is a full 40 pt row, the same
/// as a spawned tab (SPEC §3.9.4).
pub const ROW_HEIGHT_MORE: f64 = 26.0;
/// The `+N more` row including the gap below it (what the table stacks).
pub const MORE_CELL_HEIGHT: f64 = ROW_HEIGHT_MORE + ROW_GAP;
/// Centre of the first text line inside every row type, measured from the row's top, so
/// elbows and status dots line up across row types.
pub const FIRST_LINE_CENTER: f64 = ROW_TEXT_TOP + TITLE_LINE / 2.0;
/// x of the guide line: the parent glyph's centre, half a point to the right so that a
/// one-device-pixel line sits between pixel columns on a 2× display.
pub const GUIDE_X: f64 = ALIGN_X + GLYPH_SLOT / 2.0 + 0.5;
/// Where the guide starts, below the parent row's top (just under the glyph).
pub const GUIDE_TOP: f64 = 21.0;
/// Corner radius of a guide elbow (its horizontal radius is clamped to the pill edge).
pub const GUIDE_RADIUS: f64 = 4.0;
/// Running sub-agents shown in full; beyond it the list shows [`OVERFLOW_ROWS`] plus `+N more`.
pub const MAX_VISIBLE_RUNNING: usize = 4;
/// Running sub-agent rows shown once the list overflows.
pub const OVERFLOW_ROWS: usize = 3;

// --- tab colours (SPEC §3.16) -----------------------------------------------------------

/// Share of the hue in the faint row tint. No row is tinted any more (the hue lives in the
/// mark, SPEC §3.16.3); the text-contrast derivation still assumes this tint behind it, a
/// stricter bound than the plain surface.
pub const TAB_TINT_ALPHA: f64 = 0.06;
/// Diameter of the hue dot before the terminal header's title.
pub const TAB_DOT: f64 = DOT;
/// Gap between the header dot and the title.
pub const TAB_DOT_GAP: f64 = 6.0;

// --- type sizes (SPEC §3.7.3) -----------------------------------------------------------

const SIZE_TITLE: f64 = 12.0;
const SIZE_PATH: f64 = 11.0;
const SIZE_HINT: f64 = 10.0;
const SIZE_BANNER: f64 = 12.0;

// --- motion (SPEC §3.7.6) ---------------------------------------------------------------

pub const FADE_SECS: f64 = 0.12;
pub const LIST_SECS: f64 = 0.18;
pub const COLLAPSE_SECS: f64 = 0.20;
pub const STATUS_FADE_SECS: f64 = 0.15;
pub const SPINNER_SECS: f64 = 1.0;

/// Share of the way toward black that the sidebar background moves (SPEC §3.7.1c).
const SIDEBAR_SHADE_DARK: f64 = 0.18;
const SIDEBAR_SHADE_LIGHT: f64 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const CLEAR: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.0);

    pub const fn new(r: f64, g: f64, b: f64, a: f64) -> Rgba {
        Rgba { r, g, b, a }
    }

    pub fn from_u8(rgb: (u8, u8, u8)) -> Rgba {
        let (r, g, b) = rgb;
        Rgba::new(
            f64::from(r) / 255.0,
            f64::from(g) / 255.0,
            f64::from(b) / 255.0,
            1.0,
        )
    }

    pub fn with_alpha(self, a: f64) -> Rgba {
        Rgba { a, ..self }
    }

    /// Linear mix toward `other` by `t` (0..=1); alpha is kept from `self`.
    pub fn mix(self, other: Rgba, t: f64) -> Rgba {
        Rgba {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a,
        }
    }

    /// Composite `self` (with its alpha) over an opaque `under` colour.
    pub fn over(self, under: Rgba) -> Rgba {
        Rgba {
            a: 1.0,
            ..under.mix(self, self.a)
        }
    }

    pub fn luminance(self) -> f64 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }

    /// WCAG relative luminance (each sRGB channel linearised).
    pub fn relative_luminance(self) -> f64 {
        fn linear(value: f64) -> f64 {
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// WCAG contrast ratio between two opaque colours (1..21).
    pub fn contrast(self, other: Rgba) -> f64 {
        let a = self.relative_luminance();
        let b = other.relative_luminance();
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    pub fn ns(self) -> Retained<NSColor> {
        NSColor::colorWithSRGBRed_green_blue_alpha(self.r, self.g, self.b, self.a)
    }

    pub fn cg(self) -> Retained<objc2_core_graphics::CGColor> {
        self.ns().CGColor()
    }
}

/// Colour tokens (SPEC §3.7.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub surface_terminal: Rgba,
    pub surface_sidebar: Rgba,
    pub text_strong: Rgba,
    pub text_normal: Rgba,
    pub text_muted: Rgba,
    /// The terminal header title (SPEC §3.2.5): `text.muted`'s gate, but over the
    /// lighter `surface.terminal` instead of the sidebar.
    pub text_header: Rgba,
    pub text_faint: Rgba,
    pub fill_hover: Rgba,
    pub fill_selected: Rgba,
    pub fill_selected_inactive: Rgba,
    pub fill_pressed: Rgba,
    pub status_working: Rgba,
    pub status_attention: Rgba,
    pub status_done: Rgba,
    pub status_error: Rgba,
    pub status_bell: Rgba,
    /// `fill.selected` composited over the terminal, opaque (for floating pills).
    pub surface_popover: Rgba,
    /// The sub-agent guide, the only line in the app (SPEC §3.9.4): fg at 16%.
    pub line_guide: Rgba,
    /// The tab palette (SPEC §3.16.1), muted and blended toward `surface.sidebar`.
    pub tab_hues: [Rgba; HUE_SLOTS],
    /// The accent of an on/selected control (the Settings switches' on track): the palette's
    /// blue hue at full strength, per scheme.
    pub accent: Rgba,
}

/// WCAG contrast gates for the text tokens: AAA (7:1) with a small margin for titles, AA
/// (4.5:1) with a small margin for secondary text.
const CONTRAST_TITLE: f64 = 7.2;
const CONTRAST_SECONDARY: f64 = 4.6;
/// The contrast the full-strength ink must reach on a selected tinted row, so that
/// `text.strong` (95%) still clears [`CONTRAST_TITLE`].
const CONTRAST_INK: f64 = 8.5;

/// Raw values read from the Ghostty config; `None` = could not be read (fallback used).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeInputs {
    pub background: Option<(u8, u8, u8)>,
    pub foreground: Option<(u8, u8, u8)>,
    pub red: Option<(u8, u8, u8)>,
    pub green: Option<(u8, u8, u8)>,
    pub yellow: Option<(u8, u8, u8)>,
    /// Primary `font-family` of the terminal.
    pub font_family: Option<String>,
    /// Top `window-padding-y` of the terminal, in points.
    pub padding_y: Option<f64>,
}

impl Theme {
    pub fn from_inputs(inputs: &ThemeInputs) -> Theme {
        // Fallbacks only apply when the config cannot be read.
        let bg = Rgba::from_u8(inputs.background.unwrap_or((0x1e, 0x1e, 0x2e)));
        let fg = Rgba::from_u8(inputs.foreground.unwrap_or((0xcd, 0xd6, 0xf4)));
        let red = Rgba::from_u8(inputs.red.unwrap_or((0xe0, 0x6c, 0x75)));
        let green = Rgba::from_u8(inputs.green.unwrap_or((0x98, 0xc3, 0x79)));
        let yellow = Rgba::from_u8(inputs.yellow.unwrap_or((0xe5, 0xc0, 0x7b)));
        let dark = bg.luminance() < 0.5;
        let black = Rgba::new(0.0, 0.0, 0.0, 1.0);
        let shade = if dark {
            SIDEBAR_SHADE_DARK
        } else {
            SIDEBAR_SHADE_LIGHT
        };
        let fill_selected = fg.with_alpha(0.08);
        let surface_sidebar = bg.mix(black, shade);
        let (chroma, light) = if dark { (0.54, 0.62) } else { (0.54, 0.42) };
        let tab_hues = tab_palette(surface_sidebar, chroma, light);
        // The text tokens come from the theme's own foreground, moved toward the readable
        // extreme of the scheme only as far as the contrast gates need (SPEC §3.7.2). The
        // backgrounds each token must clear are the sidebar in every row state: plain,
        // hovered, pressed, selected (key and inactive) and tinted by each of the eight tab
        // hues (SPEC §3.7.5b, §3.16.3).
        let selected = row_backgrounds(surface_sidebar, fg, &tab_hues, &[0.05, 0.08, 0.11]);
        let unselected = row_backgrounds(surface_sidebar, fg, &tab_hues, &[0.0, 0.04, 0.11]);
        let mut secondary = row_backgrounds(
            surface_sidebar,
            fg,
            &tab_hues,
            &[0.0, 0.04, 0.05, 0.08, 0.11],
        );
        secondary.push(bg);
        secondary.push(fill_selected.over(bg));
        let ink = text_ink(fg, &selected, dark);
        Theme {
            dark,
            surface_terminal: bg,
            surface_sidebar,
            text_strong: ink.with_alpha(0.95),
            text_normal: ink.with_alpha(text_alpha(ink, &unselected, CONTRAST_TITLE)),
            text_muted: ink.with_alpha(text_alpha(ink, &secondary, CONTRAST_SECONDARY)),
            text_header: ink.with_alpha(text_alpha(ink, &[bg], CONTRAST_SECONDARY)),
            text_faint: fg.with_alpha(0.24),
            fill_hover: fg.with_alpha(0.04),
            fill_selected,
            fill_selected_inactive: fg.with_alpha(0.05),
            fill_pressed: fg.with_alpha(0.11),
            status_working: fg.with_alpha(0.55),
            status_attention: yellow,
            status_done: green,
            status_error: red,
            status_bell: fg.with_alpha(0.38),
            surface_popover: fill_selected.over(bg),
            line_guide: fg.with_alpha(0.16),
            tab_hues,
            accent: hsl(HUE_ANGLES[5], chroma, light),
        }
    }

    /// One palette hue by slot (out-of-range slots wrap, so a stale slot still draws).
    pub fn tab_hue(&self, slot: u8) -> Rgba {
        self.tab_hues[slot as usize % HUE_SLOTS]
    }
}

// --- tab palette (SPEC §3.16.1) --------------------------------------------------------

/// The palette's hue names, in slot order.
pub const HUE_NAMES: [&str; HUE_SLOTS] = [
    "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink",
];

const HUE_SLOTS: usize = HUE_COUNT as usize;
/// Fixed hue angles in degrees, one per slot; chroma and lightness are per scheme, so every
/// hue keeps the same visual weight (SPEC §3.16.1).
const HUE_ANGLES: [f64; HUE_SLOTS] = [4.0, 28.0, 52.0, 140.0, 174.0, 214.0, 276.0, 330.0];
/// How far each hue is blended toward `surface.sidebar`: the muted range, never neon.
const HUE_BLEND: f64 = 0.42;

/// The backgrounds a text token must clear: the sidebar, each tab hue's faint tint, and
/// for each of those one composite per state alpha in `fills` (`0.0` = the plain surface).
fn row_backgrounds(surface: Rgba, fg: Rgba, hues: &[Rgba; HUE_SLOTS], fills: &[f64]) -> Vec<Rgba> {
    let mut bases = vec![surface];
    for hue in hues {
        bases.push(hue.with_alpha(TAB_TINT_ALPHA).over(surface));
    }
    let mut out = Vec::with_capacity(bases.len() * fills.len());
    for base in bases {
        for alpha in fills {
            out.push(fg.with_alpha(*alpha).over(base));
        }
    }
    out
}

/// The smallest alpha (rounded up to 2 decimals) at which `ink` reaches `target` WCAG
/// contrast over every `background`. The ink is the readable extreme of its scheme, so
/// contrast rises monotonically with alpha.
fn text_alpha(ink: Rgba, backgrounds: &[Rgba], target: f64) -> f64 {
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..40 {
        let mid = (low + high) / 2.0;
        let readable = backgrounds
            .iter()
            .all(|bg| ink.with_alpha(mid).over(*bg).contrast(*bg) >= target);
        if readable {
            high = mid;
        } else {
            low = mid;
        }
    }
    (high * 100.0).ceil() / 100.0
}

/// The colour the text tokens blend toward: the theme foreground, moved toward the
/// readable extreme of its scheme (white in a dark one, black in a light one) and only until
/// the full-strength ink clears [`CONTRAST_INK`] on every selected tinted row (Catppuccin
/// Latte's foreground alone does not). A dark theme whose foreground is only moderately
/// bright (Solarized Dark) needs the opposite direction: darkening it would destroy it.
/// When no step clears the gate (a very low-contrast theme), the ink is the best contrast
/// either extreme can reach, never worse than the foreground itself.
fn text_ink(fg: Rgba, backgrounds: &[Rgba], dark: bool) -> Rgba {
    let white = Rgba::new(1.0, 1.0, 1.0, 1.0);
    let black = Rgba::new(0.0, 0.0, 0.0, 1.0);
    let (own, other) = if dark { (white, black) } else { (black, white) };
    if clears_ink(fg, backgrounds) {
        return fg;
    }
    let candidate = ink_toward(fg, own, backgrounds);
    if clears_ink(candidate, backgrounds) {
        return candidate;
    }
    let fallback = ink_toward(fg, other, backgrounds);
    if worst_contrast(fallback, backgrounds) > worst_contrast(candidate, backgrounds) {
        fallback
    } else {
        candidate
    }
}

/// The foreground moved the shortest way toward `extreme` that clears [`CONTRAST_INK`] on
/// every `background`; when nothing on that path does, the best the path can do.
fn ink_toward(fg: Rgba, extreme: Rgba, backgrounds: &[Rgba]) -> Rgba {
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..40 {
        let mid = (low + high) / 2.0;
        if clears_ink(fg.mix(extreme, mid), backgrounds) {
            high = mid;
        } else {
            low = mid;
        }
    }
    let candidate = fg.mix(extreme, high);
    if clears_ink(candidate, backgrounds) {
        return candidate;
    }
    best_on_path(fg, extreme, backgrounds)
}

/// The step toward `extreme` (in 1% steps) with the highest worst-case contrast.
fn best_on_path(fg: Rgba, extreme: Rgba, backgrounds: &[Rgba]) -> Rgba {
    let mut best = fg;
    let mut best_contrast = worst_contrast(fg, backgrounds);
    for step in 1..=100 {
        let candidate = fg.mix(extreme, f64::from(step) / 100.0);
        let contrast = worst_contrast(candidate, backgrounds);
        if contrast > best_contrast {
            best = candidate;
            best_contrast = contrast;
        }
    }
    best
}

fn clears_ink(color: Rgba, backgrounds: &[Rgba]) -> bool {
    worst_contrast(color, backgrounds) >= CONTRAST_INK
}

/// The lowest contrast `color` reaches over any of the `backgrounds`.
fn worst_contrast(color: Rgba, backgrounds: &[Rgba]) -> f64 {
    backgrounds
        .iter()
        .map(|bg| color.over(*bg).contrast(*bg))
        .fold(f64::INFINITY, f64::min)
}

/// The eight palette hues for one scheme: fixed angles, one chroma and lightness, blended
/// toward the sidebar surface.
fn tab_palette(surface_sidebar: Rgba, chroma: f64, lightness: f64) -> [Rgba; HUE_SLOTS] {
    let mut hues = [Rgba::CLEAR; HUE_SLOTS];
    for (index, angle) in HUE_ANGLES.into_iter().enumerate() {
        let pure = hsl(angle, chroma, lightness);
        hues[index] = pure.mix(surface_sidebar, HUE_BLEND);
    }
    hues
}

/// HSL to sRGB (hue in degrees, saturation and lightness in 0..1).
fn hsl(hue: f64, saturation: f64, lightness: f64) -> Rgba {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let hue = hue.rem_euclid(360.0) / 60.0;
    let sector = hue as usize % 6;
    let x = chroma * (1.0 - (hue % 2.0 - 1.0).abs());
    let (r, g, b) = match sector {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = lightness - chroma / 2.0;
    Rgba::new(r + m, g + m, b + m, 1.0)
}

impl Default for Theme {
    fn default() -> Self {
        Theme::from_inputs(&ThemeInputs::default())
    }
}

// --- fonts (SPEC §3.7.3) ----------------------------------------------------------------

/// Sidebar fonts, built once per theme change.
pub struct Fonts {
    pub title: Retained<NSFont>,
    pub path: Retained<NSFont>,
    pub hint: Retained<NSFont>,
    pub banner: Retained<NSFont>,
}

/// The terminal's family, else SF Mono, else the system monospaced font.
fn sidebar_font(family: Option<&str>, size: f64) -> Retained<NSFont> {
    let candidates = [family, Some("SF Mono")];
    for name in candidates.into_iter().flatten() {
        if let Some(font) = NSFont::fontWithName_size(&NSString::from_str(name), size) {
            return font;
        }
    }
    // SAFETY: reading an AppKit weight constant.
    let regular = unsafe { NSFontWeightRegular };
    NSFont::monospacedSystemFontOfSize_weight(size, regular)
}

/// Whether `font` can draw every character of `text` with its own glyphs, without falling
/// back to another font. Used to pick agent marks (SPEC §3.8.2) that the terminal font lacks.
pub fn font_renders(font: &NSFont, text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return true;
    }
    // SAFETY: NSFont and CTFont are toll-free bridged (Apple docs); the +1 reference stays alive.
    let raw = Retained::into_raw(font.retain()) as *mut objc2_core_text::CTFont;
    let Some(ct_font) = (unsafe { Retained::from_raw(raw) }) else {
        return false;
    };
    let mut glyphs = vec![0u16; units.len()];
    let mapped = unsafe {
        ct_font.glyphs_for_characters(
            NonNull::from(&units[0]),
            NonNull::from(&mut glyphs[0]),
            units.len() as isize,
        )
    };
    mapped && glyphs.iter().all(|&glyph| glyph != 0)
}

impl Fonts {
    fn build(family: Option<&str>) -> Fonts {
        Fonts {
            title: sidebar_font(family, SIZE_TITLE),
            path: sidebar_font(family, SIZE_PATH),
            hint: sidebar_font(family, SIZE_HINT),
            banner: sidebar_font(family, SIZE_BANNER),
        }
    }
}

// --- layout options (sidebar.compact / show_cwd / vibrancy) ----------------------------

/// Sidebar presentation options from `config.toml` (SPEC §8.2, §3.8.3, §3.9.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub compact: bool,
    pub show_path: bool,
    pub vibrancy: bool,
    /// Show agent activity in the subtitle instead of the path (SPEC §3.8.3).
    pub agent_activity: bool,
    /// Show sub-agent rows under their parent tab (SPEC §3.9.4).
    pub show_subagents: bool,
    /// Show each tab's palette hue: accent bar, row tint and header dot (SPEC §3.16.4).
    pub tab_colors: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            compact: false,
            show_path: true,
            vibrancy: false,
            agent_activity: true,
            show_subagents: true,
            tab_colors: true,
        }
    }
}

impl Layout {
    /// Rows show only the title line.
    pub fn single_line(&self) -> bool {
        self.compact || !self.show_path
    }

    pub fn row_height(&self) -> f64 {
        if self.single_line() {
            ROW_HEIGHT_COMPACT
        } else {
            ROW_HEIGHT
        }
    }

    /// Height of a table row: the pill plus the gap.
    pub fn cell_height(&self) -> f64 {
        self.row_height() + ROW_GAP
    }

    /// Distance from the window top to the centre of the first row's title.
    pub fn first_title_center(&self) -> f64 {
        let in_row = if self.single_line() {
            self.row_height() / 2.0
        } else {
            ROW_TEXT_TOP + TITLE_LINE / 2.0
        };
        CONTENT_TOP + ROW_GAP / 2.0 + in_row
    }
}

thread_local! {
    static LAYOUT: Cell<Layout> = const { Cell::new(Layout {
        compact: false,
        show_path: true,
        vibrancy: false,
        agent_activity: true,
        show_subagents: true,
        tab_colors: true,
    }) };
}

pub fn layout() -> Layout {
    LAYOUT.with(Cell::get)
}

/// Install new layout options and notify observers if they changed.
pub fn set_layout(layout: Layout) {
    if LAYOUT.with(|cell| cell.replace(layout)) != layout {
        notify();
    }
}

// --- global current theme + observers --------------------------------------------------

type Observer = Rc<dyn Fn(&Theme)>;

struct State {
    inputs: ThemeInputs,
    theme: Theme,
    fonts: Rc<Fonts>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static OBSERVERS: RefCell<Vec<Observer>> = const { RefCell::new(Vec::new()) };
}

/// The current colour tokens.
pub fn current() -> Theme {
    STATE.with(|state| match state.borrow().as_ref() {
        Some(s) => s.theme,
        None => Theme::default(),
    })
}

/// The current fonts (cheap `Rc` clone).
pub fn fonts() -> Rc<Fonts> {
    STATE.with(|state| match state.borrow().as_ref() {
        Some(s) => s.fonts.clone(),
        None => Rc::new(Fonts::build(None)),
    })
}

/// Terminal top padding (points) used to line the first terminal row up with the first tab row.
pub fn terminal_padding_y() -> f64 {
    STATE.with(|state| {
        state
            .borrow()
            .as_ref()
            .and_then(|s| s.inputs.padding_y)
            .unwrap_or(0.0)
    })
}

pub fn subscribe(observer: impl Fn(&Theme) + 'static) {
    OBSERVERS.with(|observers| observers.borrow_mut().push(Rc::new(observer)));
}

/// Install new inputs and notify observers, but only if something changed.
pub fn set(inputs: ThemeInputs) {
    let unchanged = STATE.with(|state| state.borrow().as_ref().is_some_and(|s| s.inputs == inputs));
    if unchanged {
        return;
    }
    let theme = Theme::from_inputs(&inputs);
    let fonts = Rc::new(Fonts::build(inputs.font_family.as_deref()));
    STATE.with(|state| {
        *state.borrow_mut() = Some(State {
            inputs,
            theme,
            fonts,
        });
    });
    notify();
}

/// Tell every observer about the current theme.
pub fn notify() {
    let theme = current();
    let observers: Vec<Observer> = OBSERVERS.with(|observers| observers.borrow().clone());
    for observer in observers {
        observer(&theme);
    }
}

#[cfg(test)]
mod tests;
