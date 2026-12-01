//! The Ghostty theme catalogue and the light/dark resolution (SPEC §3.14.2, §3.14.3).
//!
//! Pure listing and resolution logic plus thin readers over the real theme directories
//! (the user's, then the bundled ones, mirroring Ghostty's own search order); nothing
//! here mutates anything.

use crate::config;
use std::path::{Path, PathBuf};

/// Rule-3.14.3.3 default for the light side (used whenever nothing better is known).
pub const DEFAULT_LIGHT: &str = "Catppuccin Latte";
/// Rule-3.14.3.3 default for the dark side (used whenever nothing better is known).
pub const DEFAULT_DARK: &str = "Catppuccin Mocha";

/// The resolved `theme = light:<light>,dark:<dark>` pair for Flaude's final override layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedThemes {
    pub light: String,
    pub dark: String,
}

/// Theme names for a directory of theme files, sorted case-insensitively (the order the
/// Settings pop-ups show). Subdirectories, dotfiles (`.DS_Store`) and files the user cannot
/// read are skipped. Symlinked theme files count (dotfile managers link them): `metadata`
/// follows links, where `DirEntry::file_type` would not.
pub fn available_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter(|entry| entry.path().metadata().is_ok_and(|meta| meta.is_file()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// The one user theme directory Ghostty searches before the resources dir, or `None`
/// when even the home directory is unknown.
pub fn user_themes_dir() -> Option<PathBuf> {
    user_themes_dir_in(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The pure form of [`user_themes_dir`], mirroring Ghostty's own search
/// (`vendor/ghostty/src/config/theme.zig`, `Location.user` -> `internal_os.xdg.config`):
/// `$XDG_CONFIG_HOME/ghostty/themes` when the variable is set and non-empty, else
/// `$HOME/.config/ghostty/themes`.
fn user_themes_dir_in(
    xdg_config_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let base = match xdg_config_home {
        Some(xdg) if !xdg.is_empty() => PathBuf::from(xdg),
        _ => PathBuf::from(home?).join(".config"),
    };
    Some(base.join("ghostty").join("themes"))
}

/// Merge theme directories in search order (Ghostty loads the first match, so earlier
/// directories shadow later ones): duplicate names are listed once and the merged list
/// is sorted case-insensitively (the order the Settings pop-ups show).
pub fn merge_theme_dirs(dirs: &[PathBuf]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for dir in dirs {
        for name in available_in(dir) {
            let lower = name.to_lowercase();
            let duplicate = names
                .iter()
                .any(|existing| existing.to_lowercase() == lower);
            if !duplicate {
                names.push(name);
            }
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Every theme name Ghostty can load: the user's themes dir (its search order puts it
/// first, so a user theme shadows the bundled copy of the same name) merged into the
/// bundled catalogue.
pub fn catalogue() -> Vec<String> {
    let bundled_dir: PathBuf = crate::ghostty::resources_dir().join("themes");
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = user_themes_dir() {
        dirs.push(dir);
    }
    dirs.push(bundled_dir);
    merge_theme_dirs(&dirs)
}

/// The light/dark names the user's own Ghostty config currently resolves to (`theme = …`),
/// used to prefill the Settings pop-ups before any Flaude override exists.
pub fn effective_from_user_config(extra: Option<&Path>) -> (Option<String>, Option<String>) {
    let spec = crate::ghostty::config_text::ConfigText::load(extra)
        .primary("theme")
        .unwrap_or_default()
        .to_string();
    config::parse_theme_spec(&spec)
}

/// The theme name `name` stands for: an exact match in `known` first, then a
/// case-insensitive one. An absolute path is its own name when it points at a readable
/// file (Ghostty loads those directly, `vendor/ghostty/src/config/theme.zig`; anything
/// else would make the written override unloadable). `None` when the name is empty or
/// matches nothing.
fn canonical<'a>(name: Option<&'a str>, known: &'a [String]) -> Option<&'a str> {
    let name = name?.trim();
    if name.is_empty() {
        return None;
    }
    let path = Path::new(name);
    if path.is_absolute() {
        if path.is_file() {
            return Some(name);
        }
        return None;
    }
    let exact = known.iter().find(|candidate| candidate.as_str() == name);
    let hit = exact.or_else(|| {
        known
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(name))
    });
    hit.map(|candidate| candidate.as_str())
}

/// The user's Ghostty `theme` spec as a usable distinct light/dark pair: both sides must be
/// known, and the sides must differ (SPEC §3.14.3.2).
fn distinct_pair<'a>(
    user: (Option<&'a str>, Option<&'a str>),
    known: &'a [String],
) -> Option<(&'a str, &'a str)> {
    let light = canonical(user.0, known)?;
    let dark = canonical(user.1, known)?;
    if light == dark {
        return None;
    }
    Some((light, dark))
}

/// Resolve the light/dark theme pair (SPEC §3.14.3), pure and total: the inputs are the
/// configured `light_theme`/`dark_theme` names, the user's Ghostty `theme` spec as parsed
/// by [`config::parse_theme_spec`], and the theme catalogue (user themes first, then the
/// bundled ones).
///
/// 1. a configured name wins for its side;
/// 2. else the user's Ghostty pair when both sides are known and differ;
/// 3. else the dark side keeps the user's single theme (the one name both sides share, or
///    the one side the spec names) — [`DEFAULT_DARK`] when there is none — and the light
///    side is [`DEFAULT_LIGHT`].
///
/// A name that matches no bundled theme is ignored, so the override line stays loadable
/// and mode switches keep changing the terminal even after a theme file disappears.
pub fn resolve_themes<'a>(
    configured_light: Option<&'a str>,
    configured_dark: Option<&'a str>,
    user: (Option<&'a str>, Option<&'a str>),
    known: &'a [String],
) -> ResolvedThemes {
    let distinct = distinct_pair(user, known);
    let single = if distinct.is_none() {
        single_theme(user, known)
    } else {
        None
    };
    let light = canonical(configured_light, known)
        .or(distinct.map(|(light, _)| light))
        .unwrap_or(DEFAULT_LIGHT);
    let dark = canonical(configured_dark, known)
        .or(distinct.map(|(_, dark)| dark))
        .or(single)
        .unwrap_or(DEFAULT_DARK);
    ResolvedThemes {
        light: light.to_string(),
        dark: dark.to_string(),
    }
}

/// The user's theme when the spec names exactly one theme: `theme = X`, the same name on
/// both sides (case-insensitive), or one side left unnamed. `None` for a broken pair
/// (two different names, one of them unknown): nothing there is safe to keep.
fn single_theme<'a>(
    user: (Option<&'a str>, Option<&'a str>),
    known: &'a [String],
) -> Option<&'a str> {
    let named = match (user.0, user.1) {
        (Some(light), Some(dark)) if light.eq_ignore_ascii_case(dark) => Some(light),
        (Some(one), None) => Some(one),
        (None, Some(one)) => Some(one),
        _ => None,
    };
    canonical(named, known)
}

/// The pair for the final override layer (SPEC §3.14.4): always written, resolved from the
/// configured names, the user's Ghostty `theme` spec and the theme catalogue.
pub fn resolved_themes(appearance: &config::Appearance, extra: Option<&Path>) -> ResolvedThemes {
    resolved_themes_reported(appearance, extra).0
}

/// The pair plus one notice per side whose name matches nothing (SPEC §3.14.3): the pair
/// still resolves (the override stays loadable), the notice goes to the config-problems
/// path and is surfaced once.
pub fn resolved_themes_reported(
    appearance: &config::Appearance,
    extra: Option<&Path>,
) -> (ResolvedThemes, Vec<String>) {
    let known = catalogue();
    let user = effective_from_user_config(extra);
    let user = (user.0.as_deref(), user.1.as_deref());
    let themes = resolve_themes(
        appearance.light_theme.as_deref(),
        appearance.dark_theme.as_deref(),
        user,
        &known,
    );
    let notices = theme_notices(
        appearance.light_theme.as_deref(),
        appearance.dark_theme.as_deref(),
        user,
        &known,
    );
    (themes, notices)
}

/// One notice per configured or Ghostty-side theme name that matches no theme (pure; the
/// caller surfaces a single notice). A name that was never given produces nothing; the
/// same unknown name on both sides of the Ghostty spec (a single theme) is one notice.
pub fn theme_notices(
    configured_light: Option<&str>,
    configured_dark: Option<&str>,
    user: (Option<&str>, Option<&str>),
    known: &[String],
) -> Vec<String> {
    let mut notices = Vec::new();
    if let Some(name) = unknown_name(configured_light, known) {
        notices.push(format!(
            "appearance.light_theme: no theme named \"{name}\" (light side)"
        ));
    }
    if let Some(name) = unknown_name(configured_dark, known) {
        notices.push(format!(
            "appearance.dark_theme: no theme named \"{name}\" (dark side)"
        ));
    }
    let light = unknown_name(user.0, known);
    let dark = unknown_name(user.1, known);
    match (light, dark) {
        (Some(name), Some(other)) if name.eq_ignore_ascii_case(other) => {
            notices.push(format!("Ghostty theme: no theme named \"{name}\""));
        }
        (Some(name), _) => notices.push(format!(
            "Ghostty theme: no theme named \"{name}\" (light side)"
        )),
        (None, Some(name)) => notices.push(format!(
            "Ghostty theme: no theme named \"{name}\" (dark side)"
        )),
        (None, None) => {}
    }
    notices
}

/// `name` when it was given but matches no theme in `known` (and is not a readable
/// absolute path); `None` when the name is fine or was never given.
fn unknown_name<'a>(name: Option<&'a str>, known: &'a [String]) -> Option<&'a str> {
    let name = name.map(str::trim).filter(|name| !name.is_empty())?;
    if canonical(Some(name), known).is_none() {
        return Some(name);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Vec<String> {
        [
            "Catppuccin Frappe".to_string(),
            "Catppuccin Latte".to_string(),
            "Catppuccin Macchiato".to_string(),
            "Catppuccin Mocha".to_string(),
            "Rose Pine".to_string(),
            "Rose Pine Dawn".to_string(),
        ]
        .to_vec()
    }

    fn resolve(light: Option<&str>, dark: Option<&str>, spec: &str) -> (String, String) {
        let user = config::parse_theme_spec(spec);
        let pair = resolve_themes(
            light,
            dark,
            (user.0.as_deref(), user.1.as_deref()),
            &known(),
        );
        (pair.light, pair.dark)
    }

    #[test]
    fn explicit_keys_win_for_their_side() {
        // Rule 1 beats a distinct user pair on the configured side only.
        assert_eq!(
            resolve(
                Some("Rose Pine"),
                Some("Catppuccin Frappe"),
                "light:Catppuccin Latte,dark:Catppuccin Mocha"
            ),
            ("Rose Pine".into(), "Catppuccin Frappe".into())
        );
        assert_eq!(
            resolve(Some("Catppuccin Latte"), None, "Catppuccin Mocha"),
            ("Catppuccin Latte".into(), "Catppuccin Mocha".into())
        );
    }

    #[test]
    fn a_distinct_user_pair_is_used_as_is() {
        assert_eq!(
            resolve(None, None, "light:Rose Pine Dawn,dark:Rose Pine"),
            ("Rose Pine Dawn".into(), "Rose Pine".into())
        );
    }

    #[test]
    fn an_identical_pair_splits_into_the_latte_mocha_defaults() {
        // The reported bug: `theme = light:Catppuccin Mocha,dark:Catppuccin Mocha`.
        assert_eq!(
            resolve(None, None, "light:Catppuccin Mocha,dark:Catppuccin Mocha"),
            ("Catppuccin Latte".into(), "Catppuccin Mocha".into())
        );
        // Case differences are the same theme, so still rule 3.
        assert_eq!(
            resolve(None, None, "light:catppuccin mocha,dark:CATPPUCCIN MOCHA"),
            ("Catppuccin Latte".into(), "Catppuccin Mocha".into())
        );
    }

    #[test]
    fn a_single_user_theme_stays_on_the_dark_side() {
        assert_eq!(
            resolve(None, None, "Rose Pine"),
            ("Catppuccin Latte".into(), "Rose Pine".into())
        );
    }

    #[test]
    fn no_theme_at_all_falls_back_to_the_defaults() {
        assert_eq!(
            resolve(None, None, ""),
            ("Catppuccin Latte".into(), "Catppuccin Mocha".into())
        );
    }

    #[test]
    fn unknown_names_are_ignored_and_default_instead() {
        // An unknown configured name cannot be written back (Ghostty would reject the
        // line), so that side falls through the rules.
        assert_eq!(
            resolve(Some("No Such Theme"), Some("ALSO MISSING"), ""),
            ("Catppuccin Latte".into(), "Catppuccin Mocha".into())
        );
        // An unknown single user theme: the dark side cannot keep it, so the default.
        assert_eq!(
            resolve(None, None, "Mystery Theme"),
            ("Catppuccin Latte".into(), "Catppuccin Mocha".into())
        );
        // A half-unknown pair is neither a usable pair (rule 2) nor a single theme
        // (rule 3), so both sides take the defaults.
        assert_eq!(
            resolve(None, None, "light:Rose Pine Dawn,dark:Nope"),
            ("Catppuccin Latte".into(), "Catppuccin Mocha".into())
        );
    }

    #[test]
    fn a_one_sided_user_spec_keeps_its_named_side() {
        // `dark:X` alone: the dark side keeps X, the light side gets the default.
        assert_eq!(
            resolve(None, None, "dark:Rose Pine"),
            ("Catppuccin Latte".into(), "Rose Pine".into())
        );
        assert_eq!(
            resolve(None, None, "light:Rose Pine Dawn"),
            ("Catppuccin Latte".into(), "Rose Pine Dawn".into())
        );
    }

    #[test]
    fn configured_names_match_case_insensitively() {
        assert_eq!(
            resolve(
                Some("catppuccin latte"),
                Some("rose pine"),
                "light:Rose Pine Dawn,dark:Rose Pine"
            ),
            ("Catppuccin Latte".into(), "Rose Pine".into())
        );
    }

    fn write(dir: &Path, name: &str) {
        std::fs::write(dir.join(name), "background = #000000\n").unwrap();
    }

    #[test]
    fn names_come_sorted_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "zebra");
        write(dir.path(), "Apple");
        write(dir.path(), "banana");
        std::fs::create_dir(dir.path().join("nested")).unwrap();
        assert_eq!(
            available_in(dir.path()),
            ["Apple", "banana", "zebra"].map(str::to_string).to_vec()
        );
    }

    #[test]
    fn missing_directory_is_an_empty_list() {
        assert!(available_in(Path::new("/no/such/themes-dir")).is_empty());
    }

    #[test]
    fn the_catalogue_merges_user_themes_over_the_bundled_ones() {
        let user = tempfile::tempdir().unwrap();
        let bundled = tempfile::tempdir().unwrap();
        write(user.path(), "My Own Theme");
        write(user.path(), "catppuccin mocha"); // bundled name, different case
        write(user.path(), "zebra");
        write(bundled.path(), "Catppuccin Mocha");
        write(bundled.path(), "Catppuccin Latte");
        // Search order: the user's dir first, so it shadows the bundled copy of the
        // same theme.
        let dirs = vec![user.path().to_path_buf(), bundled.path().to_path_buf()];
        let merged = merge_theme_dirs(&dirs);
        // Every name is listed, a name from both dirs only once, sorted
        // case-insensitively across both sources.
        assert_eq!(
            merged,
            [
                "Catppuccin Latte",
                "catppuccin mocha",
                "My Own Theme",
                "zebra",
            ]
            .map(str::to_string)
            .to_vec()
        );
    }

    #[test]
    fn the_user_themes_dir_follows_xdg_or_the_home_dot_config() {
        let xdg = std::ffi::OsStr::new("/tmp/xdg-config");
        let home = std::ffi::OsStr::new("/tmp/some-home");
        assert_eq!(
            user_themes_dir_in(Some(xdg), Some(home)),
            Some(PathBuf::from("/tmp/xdg-config/ghostty/themes"))
        );
        // An empty XDG_CONFIG_HOME counts as unset (Ghostty does the same).
        let empty = std::ffi::OsStr::new("");
        assert_eq!(
            user_themes_dir_in(Some(empty), Some(home)),
            Some(PathBuf::from("/tmp/some-home/.config/ghostty/themes"))
        );
        assert_eq!(user_themes_dir_in(None, None), None);
    }

    #[test]
    fn an_absolute_path_to_a_theme_file_is_a_valid_name() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "on-the-file-system");
        let path = dir.path().join("on-the-file-system");
        let path_name = path.to_string_lossy().into_owned();
        // A bare absolute path is a single theme: it stays on the dark side (rule 3).
        let pair = resolve(None, None, &path_name);
        assert_eq!(pair, (DEFAULT_LIGHT.to_string(), path_name.clone()));
        // An explicit pair of absolute paths resolves as a pair, kept verbatim.
        let other = dir.path().join("other-theme");
        std::fs::write(&other, "background = #111111\n").unwrap();
        let other_name = other.to_string_lossy().into_owned();
        let spec = format!("light:{path_name},dark:{other_name}");
        assert_eq!(resolve(None, None, &spec), (path_name.clone(), other_name));
        // A missing absolute path is not a theme: the side falls back.
        let missing = dir.path().join("nope").to_string_lossy().into_owned();
        assert_eq!(
            resolve(None, None, &missing),
            (DEFAULT_LIGHT.into(), DEFAULT_DARK.into())
        );
        let spec = format!("light:{path_name},dark:{missing}");
        assert_eq!(
            resolve(None, None, &spec),
            (DEFAULT_LIGHT.into(), DEFAULT_DARK.into())
        );
    }

    #[test]
    fn notices_report_exactly_the_sides_that_match_nothing() {
        let ghost = "Ghost".to_string();
        let notices = theme_notices(
            Some("Catppuccin Latte"),
            Some("Nope"),
            (Some(ghost.as_str()), None),
            &known(),
        );
        assert_eq!(
            notices,
            vec![
                "appearance.dark_theme: no theme named \"Nope\" (dark side)".to_string(),
                "Ghostty theme: no theme named \"Ghost\" (light side)".to_string(),
            ]
        );
        // The same unknown name on both sides of the Ghostty spec (a single theme) is
        // one notice, without a side.
        let notices = theme_notices(None, None, (Some(ghost.as_str()), Some("GHOST")), &known());
        assert_eq!(
            notices,
            vec!["Ghostty theme: no theme named \"Ghost\"".to_string()]
        );
        // A known or absent name is never reported.
        let quiet = theme_notices(None, Some("rose pine"), (None, None), &known());
        assert!(quiet.is_empty());
    }

    #[test]
    fn symlinked_theme_files_are_listed_like_real_ones() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        std::fs::create_dir(&themes).unwrap();
        std::fs::write(themes.join("Real"), "background = #000000").unwrap();
        std::os::unix::fs::symlink(themes.join("Real"), themes.join("Linked")).unwrap();
        std::fs::create_dir(themes.join("Sub")).unwrap();
        std::fs::write(themes.join(".DS_Store"), "junk").unwrap();
        std::os::unix::fs::symlink(themes.join("nowhere"), themes.join("Broken")).unwrap();
        let mut listed = available_in(&themes);
        listed.sort();
        assert_eq!(listed, vec!["Linked", "Real"]);
        assert!(available_in(&dir.path().join("missing")).is_empty());
    }
}
