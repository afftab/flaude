//! Unit tests for the theme contrast decisions.

use super::*;

fn inputs(bg: (u8, u8, u8), fg: (u8, u8, u8)) -> ThemeInputs {
    ThemeInputs {
        background: Some(bg),
        foreground: Some(fg),
        ..Default::default()
    }
}

#[test]
fn dark_sidebar_recedes_toward_black() {
    let theme = Theme::from_inputs(&inputs((100, 100, 100), (255, 255, 255)));
    assert!(theme.dark);
    let bg = 100.0 / 255.0;
    assert!((theme.surface_sidebar.r - bg * (1.0 - SIDEBAR_SHADE_DARK)).abs() < 1e-9);
    assert!(theme.surface_sidebar.r < theme.surface_terminal.r);
}

#[test]
fn light_sidebar_recedes_toward_black() {
    let theme = Theme::from_inputs(&inputs((255, 255, 255), (0, 0, 0)));
    assert!(!theme.dark);
    assert!((theme.surface_sidebar.r - (1.0 - SIDEBAR_SHADE_LIGHT)).abs() < 1e-9);
}

#[test]
fn alpha_tokens_match_spec() {
    let theme = Theme::from_inputs(&inputs((0, 0, 0), (255, 255, 255)));
    assert_eq!(theme.text_strong.a, 0.95);
    assert_eq!(theme.text_faint.a, 0.24);
    assert_eq!(theme.fill_hover.a, 0.04);
    assert_eq!(theme.fill_selected.a, 0.08);
    assert_eq!(theme.fill_selected_inactive.a, 0.05);
    assert_eq!(theme.fill_pressed.a, 0.11);
    assert_eq!(theme.status_working.a, 0.55);
    assert_eq!(theme.status_bell.a, 0.38);
    assert_eq!(theme.line_guide.a, 0.16);
}

/// Catppuccin Mocha and Latte, the two schemes of the design screenshots.
fn design_themes() -> [Theme; 2] {
    [
        Theme::from_inputs(&inputs((0x1E, 0x1E, 0x2E), (0xCD, 0xD6, 0xF4))),
        Theme::from_inputs(&inputs((0xEF, 0xF1, 0xF5), (0x4C, 0x4F, 0x69))),
    ]
}

/// One row background: the sidebar, or a tab hue's faint tint over it. No row is tinted any more
/// (SPEC §3.16.3b); the contrast derivation keeps the tint as a stricter bound.
fn row_base(theme: &Theme, hue: Option<Rgba>) -> Rgba {
    hue.map_or(theme.surface_sidebar, |hue| {
        hue.with_alpha(TAB_TINT_ALPHA).over(theme.surface_sidebar)
    })
}

/// One cell of the contrast matrix: title >= 7:1, path >= 4.5:1, and the title clearly
/// stronger than the path.
fn assert_row_contrast(theme: &Theme, state: &str, bg: Rgba, title: Rgba) {
    let title_ratio = title.over(bg).contrast(bg);
    assert!(
        title_ratio >= 7.0,
        "{state} title contrast {title_ratio:.2} on {bg:?}"
    );
    let path_ratio = theme.text_muted.over(bg).contrast(bg);
    assert!(
        path_ratio >= 4.5,
        "{state} path contrast {path_ratio:.2} on {bg:?}"
    );
    assert!(
        title_ratio >= path_ratio + 1.5,
        "{state}: the title must read clearly stronger than the path"
    );
}

/// Every row state on one hue (or on the untinted sidebar). Pinned rows draw on the
/// plain background (their pin is a trailing glyph), so `normal` covers them.
fn assert_hue_matrix(theme: &Theme, hue: Option<Rgba>) {
    let base = row_base(theme, hue);
    let states = [
        ("normal", base, theme.text_normal),
        ("hover", theme.fill_hover.over(base), theme.text_normal),
        ("pressed", theme.fill_pressed.over(base), theme.text_normal),
        (
            "selected",
            theme.fill_selected.over(base),
            theme.text_strong,
        ),
        (
            "inactive",
            theme.fill_selected_inactive.over(base),
            theme.text_strong,
        ),
    ];
    for (state, bg, title) in states {
        assert_row_contrast(theme, state, bg, title);
    }
}

/// The WCAG contrast matrix over both schemes and every row state.
#[test]
fn text_contrast_matrix_meets_wcag_in_both_schemes() {
    for theme in design_themes() {
        let hues: Vec<Option<Rgba>> = std::iter::once(None)
            .chain(theme.tab_hues.iter().copied().map(Some))
            .collect();
        for hue in hues {
            assert_hue_matrix(&theme, hue);
        }
        assert_secondary_contrast(&theme);
    }
}

/// Secondary text is also drawn on the terminal (Settings, Activity, the find pill) and
/// on the popover: keep AA there too, and check the header title's own token.
fn assert_secondary_contrast(theme: &Theme) {
    for bg in [theme.surface_terminal, theme.surface_popover] {
        let ratio = theme.text_muted.over(bg).contrast(bg);
        assert!(ratio >= 4.5, "muted contrast {ratio:.2} on {bg:?}");
    }
    let header = theme
        .text_header
        .over(theme.surface_terminal)
        .contrast(theme.surface_terminal);
    assert!(header >= 4.5, "header title contrast {header:.2}");
}

/// The derived tokens are still foreground blends, never hard-coded greys: the
/// full-strength ink stays the theme's own foreground in a dark scheme and moves
/// toward black only in a light one.
#[test]
fn text_ink_is_theme_derived() {
    let [dark, light] = design_themes();
    assert_eq!(dark.text_normal.a, 0.89);
    assert_eq!(dark.text_muted.a, 0.65);
    assert_eq!(dark.text_header.a, 0.57);
    assert_eq!(light.text_normal.a, 0.94);
    assert_eq!(light.text_muted.a, 0.76);
    assert_eq!(light.text_header.a, 0.70);
    // A light scheme darkens its foreground: the ink is darker than the foreground.
    let light_ink = light.text_normal.with_alpha(1.0);
    assert!(light_ink.relative_luminance() < 0.08);
}

/// A theme's `background`/`foreground` pair.
type Palette = ((u8, u8, u8), (u8, u8, u8));

/// Named themes beyond the design pair, with the `background`/`foreground` of the
/// bundled Ghostty catalogue (`vendor/ghostty`); plain Solarized Dark/Light are not
/// bundled, so their canonical palette is hard-coded. The last pair is pathological:
/// a foreground barely lighter than a mid-grey background.
fn catalogue_themes() -> [(&'static str, Palette); 8] {
    [
        ("Solarized Dark", ((0x00, 0x2b, 0x36), (0x83, 0x94, 0x96))),
        ("Solarized Light", ((0xfd, 0xf6, 0xe3), (0x65, 0x7b, 0x83))),
        ("Tomorrow Night", ((0x1d, 0x1f, 0x21), (0xc5, 0xc8, 0xc6))),
        ("Gruvbox Dark", ((0x28, 0x28, 0x28), (0xeb, 0xdb, 0xb2))),
        ("Gruvbox Light", ((0xfb, 0xf1, 0xc7), (0x3c, 0x38, 0x36))),
        ("Nord", ((0x2e, 0x34, 0x40), (0xd8, 0xde, 0xe9))),
        ("Dracula", ((0x28, 0x2a, 0x36), (0xf8, 0xf8, 0xf2))),
        ("low contrast", ((0x70, 0x70, 0x70), (0x7a, 0x7a, 0x7a))),
    ]
}

/// One hue's row states keep the title at AA (4.5:1) and the path at 3:1; `worst` tracks
/// the lowest selected-row contrast of the theme foreground and of the derived ink.
fn assert_catalogue_rows(
    theme: &Theme,
    name: &str,
    fg: Rgba,
    hue: Option<Rgba>,
    worst: &mut (f64, f64),
) {
    let base = row_base(theme, hue);
    let states = [
        ("normal", base, theme.text_normal),
        ("hover", theme.fill_hover.over(base), theme.text_normal),
        ("pressed", theme.fill_pressed.over(base), theme.text_normal),
        (
            "selected",
            theme.fill_selected.over(base),
            theme.text_strong,
        ),
        (
            "inactive",
            theme.fill_selected_inactive.over(base),
            theme.text_strong,
        ),
    ];
    for (state, bg, title) in states {
        let ratio = title.over(bg).contrast(bg);
        assert!(ratio >= 4.5, "{name} {state} title contrast {ratio:.2}");
    }
    let path = theme.text_muted.over(base).contrast(base);
    assert!(path >= 3.0, "{name} path contrast {path:.2}");
    let selected = theme.fill_selected.over(base);
    worst.0 = worst.0.min(fg.over(selected).contrast(selected));
    worst.1 = worst
        .1
        .min(theme.text_strong.with_alpha(1.0).contrast(selected));
}

/// Every row state on every hue keeps the title at AA (4.5:1) and the path at 3:1 on any
/// theme the user can pick in Settings: the AAA/AA targets are the goal, these are the
/// floor. Before the fix the ink of every dark theme with a moderately bright foreground
/// (Solarized Dark, Tomorrow Night, Gruvbox Dark, Nord) was pure black: 1.2-1.5:1.
#[test]
fn text_stays_readable_on_every_catalogue_theme() {
    for (name, (bg, fg)) in catalogue_themes() {
        let theme = Theme::from_inputs(&inputs(bg, fg));
        let fg = Rgba::from_u8(fg);
        let mut worst = (f64::INFINITY, f64::INFINITY);
        let hues = std::iter::once(None).chain(theme.tab_hues.iter().copied().map(Some));
        for hue in hues {
            assert_catalogue_rows(&theme, name, fg, hue, &mut worst);
        }
        for surface in [theme.surface_terminal, theme.surface_popover] {
            let ratio = theme.text_muted.over(surface).contrast(surface);
            assert!(ratio >= 3.0, "{name} muted contrast {ratio:.2}");
        }
        let header = theme
            .text_header
            .over(theme.surface_terminal)
            .contrast(theme.surface_terminal);
        assert!(header >= 3.0, "{name} header title contrast {header:.2}");
        // The ink is never worse than the theme's own foreground on a selected row.
        assert!(
            worst.1 >= worst.0,
            "{name}: ink {0:.2} vs foreground {1:.2}",
            worst.1,
            worst.0
        );
    }
}

/// The finding itself: Solarized Dark's foreground (#839496 on #002b36, ~4.4:1) is not
/// darkened to black; a dark scheme brightens its ink toward white instead.
#[test]
fn a_moderately_bright_dark_theme_brightens_its_ink() {
    let theme = Theme::from_inputs(&inputs((0x00, 0x2b, 0x36), (0x83, 0x94, 0x96)));
    assert!(theme.dark);
    let fg = Rgba::from_u8((0x83, 0x94, 0x96));
    let ink = theme.text_strong.with_alpha(1.0);
    assert!(
        ink.relative_luminance() > fg.relative_luminance(),
        "the ink is brighter than the foreground, not black"
    );
    let title = theme
        .text_normal
        .over(theme.surface_sidebar)
        .contrast(theme.surface_sidebar);
    assert!(title >= 7.0, "AAA title contrast {title:.2}");
    // A light scheme still darkens its ink (Catppuccin Latte, see above).
    let light = Theme::from_inputs(&inputs((0xfd, 0xf6, 0xe3), (0x65, 0x7b, 0x83)));
    let light_fg = Rgba::from_u8((0x65, 0x7b, 0x83));
    assert!(light.text_strong.with_alpha(1.0).relative_luminance() < light_fg.relative_luminance());
}

/// A theme whose foreground can never clear the ink gate gets the best contrast the
/// palette allows (white here), with the text tokens at full strength: no black, no NaN.
#[test]
fn an_unreachable_gate_keeps_the_best_contrast() {
    let theme = Theme::from_inputs(&inputs((0x70, 0x70, 0x70), (0x7a, 0x7a, 0x7a)));
    assert!(theme.dark);
    let ink = theme.text_strong.with_alpha(1.0);
    for channel in [ink.r, ink.g, ink.b, theme.text_normal.a, theme.text_muted.a] {
        assert!(channel.is_finite());
    }
    assert!(ink.relative_luminance() > Rgba::from_u8((0x7a, 0x7a, 0x7a)).relative_luminance());
    assert_eq!(theme.text_normal.a, 1.0);
}

#[test]
fn nested_row_geometry_matches_the_spec_axes() {
    // SPEC §3.9.4 at the default sidebar width.
    assert_eq!(NEST_PILL_X, 30.0);
    assert_eq!(NEST_PILL_X + NEST_PAD_X, 38.0);
    assert_eq!(NEST_PILL_X + NEST_PAD_X + GLYPH_SLOT + GLYPH_GAP, 58.0);
    assert_eq!(GUIDE_X, 27.5);
    // the first-line centre is 13 in both row types
    assert_eq!(FIRST_LINE_CENTER, 13.0);
    assert_eq!((ROW_HEIGHT_CHILD - TITLE_LINE) / 2.0, 5.0);
}

#[test]
fn popover_is_opaque_composite() {
    let theme = Theme::from_inputs(&inputs((0, 0, 0), (255, 255, 255)));
    assert_eq!(theme.surface_popover.a, 1.0);
    assert!((theme.surface_popover.r - 0.08).abs() < 1e-9);
}

#[test]
fn layout_row_heights() {
    let normal = Layout::default();
    assert_eq!(normal.row_height(), 40.0);
    assert_eq!(normal.cell_height(), 42.0);
    let compact = Layout {
        compact: true,
        ..normal
    };
    assert_eq!(compact.row_height(), 30.0);
    let no_path = Layout {
        show_path: false,
        ..normal
    };
    assert!(no_path.single_line());
    // The title is centred in the row, so the compact first title sits at row_height / 2.
    assert_eq!(
        compact.first_title_center(),
        CONTENT_TOP + ROW_GAP / 2.0 + 15.0
    );
    assert_eq!(
        normal.first_title_center(),
        CONTENT_TOP + ROW_GAP / 2.0 + 13.0
    );
}

/// The row background under a tab: the hue's faint tint over the sidebar.
fn tinted_row(theme: &Theme, hue: Rgba) -> Rgba {
    hue.with_alpha(TAB_TINT_ALPHA).over(theme.surface_sidebar)
}

#[test]
fn tab_palette_has_eight_distinct_hues_per_scheme() {
    for theme in [
        Theme::from_inputs(&inputs((0x1E, 0x1E, 0x2E), (0xCD, 0xD6, 0xF4))),
        Theme::from_inputs(&inputs((0xEF, 0xF1, 0xF5), (0x4C, 0x4F, 0x69))),
    ] {
        let mut seen = std::collections::HashSet::new();
        for slot in 0..HUE_SLOTS {
            let hue = theme.tab_hues[slot];
            seen.insert(format!(
                "{:02x}{:02x}{:02x}",
                (hue.r * 255.0) as u8,
                (hue.g * 255.0) as u8,
                (hue.b * 255.0) as u8
            ));
        }
        assert_eq!(seen.len(), HUE_SLOTS, "every hue is distinct");
        for hue in theme.tab_hues {
            assert_eq!(hue.a, 1.0, "a palette hue is opaque");
        }
    }
}

#[test]
fn title_text_keeps_aa_contrast_on_every_tinted_row() {
    // WCAG AA for normal text is 4.5:1 (SPEC §3.16.3). The title is drawn in
    // `text_strong` while its row is selected and in `text_normal` otherwise; the tint
    // must keep the strong title above AA and never lower either one.
    for theme in [
        Theme::from_inputs(&inputs((0x1E, 0x1E, 0x2E), (0xCD, 0xD6, 0xF4))),
        Theme::from_inputs(&inputs((0xEF, 0xF1, 0xF5), (0x4C, 0x4F, 0x69))),
    ] {
        for hue in theme.tab_hues {
            let row = tinted_row(&theme, hue);
            let strong = theme.text_strong.over(row);
            let ratio = strong.contrast(row);
            assert!(ratio >= 4.5, "contrast {ratio:.2} on {hue:?}");
            // The tint stays faint: it moves the row's luminance by well under a third,
            // so the normal title token keeps essentially its untinted contrast.
            let plain = theme
                .text_normal
                .over(theme.surface_sidebar)
                .contrast(theme.surface_sidebar);
            let tinted = theme.text_normal.over(row).contrast(row);
            assert!(
                tinted >= plain * 0.9,
                "{tinted:.2} vs {plain:.2} on {hue:?}"
            );
        }
    }
}

#[test]
fn accent_is_a_scheme_specific_blue() {
    let [dark, light] = design_themes();
    for theme in [&dark, &light] {
        assert_eq!(theme.accent.a, 1.0);
        let strongest = theme.accent.r.max(theme.accent.g).max(theme.accent.b);
        let weakest = theme.accent.r.min(theme.accent.g).min(theme.accent.b);
        assert!(strongest - weakest > 0.2, "the accent is a real hue");
    }
    assert_ne!(dark.accent, light.accent);
    assert!(light.accent.luminance() < dark.accent.luminance());
}

#[test]
fn tab_hues_are_muted_and_the_tint_is_faint() {
    let dark = Theme::from_inputs(&inputs((0x1E, 0x1E, 0x2E), (0xCD, 0xD6, 0xF4)));
    for hue in dark.tab_hues {
        // No neon: the strongest channel of a muted hue stays well below full saturation.
        let strongest = hue.r.max(hue.g).max(hue.b);
        let weakest = hue.r.min(hue.g).min(hue.b);
        assert!(strongest - weakest < 0.30, "{hue:?}");
    }
    // the tint is faint: 6% of the hue over the sidebar
    let tint = dark.tab_hues[0]
        .with_alpha(TAB_TINT_ALPHA)
        .over(dark.surface_sidebar);
    assert!((tint.r - dark.surface_sidebar.r).abs() < 0.08);
}

#[test]
fn row_geometry_adds_up() {
    assert_eq!(2.0 * ROW_TEXT_TOP + TITLE_LINE + PATH_LINE, ROW_HEIGHT);
    assert_eq!(ROW_TEXT_TOP, 5.0);
    assert_eq!(ROW_INSET_X + ROW_PAD_X, ALIGN_X);
}
