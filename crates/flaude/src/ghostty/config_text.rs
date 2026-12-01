//! Plain-text reader for the few Ghostty settings the C API cannot return
//! (`font-family`, `window-padding-y`). Files are read in Ghostty's load order, so later
//! assignments win, exactly like the real config.

use std::path::{Path, PathBuf};

/// Flaude's defaults, loaded before the user's own files (SPEC §3.7.1d).
pub const DEFAULTS: &str = include_str!("../../resources/flaude-defaults.conf");

/// Flaude's final override, loaded after the user's files and after `extra_config` (SPEC
/// §4.3.2d). A `title = ...` line in the user's Ghostty config makes libghostty ignore every
/// terminal title change ("ignoring title change request since static title is set via
/// config"), which would silence the agent titles of §3.10.3 and the hint of §3.13. Ghostty
/// treats an empty value as "reset to default" (the field default is unset), so this clears
/// the static title without editing any user file.
pub const OVERRIDE: &str = "title =\n";

/// The final override layer's text (SPEC §3.14.4): always the `title` reset plus the
/// resolved light/dark theme pair, so Light/Dark mode always changes the terminal even
/// when the user's own `theme` is the same on both sides. Written after every user file
/// and after `extra_config`.
pub fn override_text(themes: &crate::themes::ResolvedThemes) -> String {
    format!(
        "{}theme = light:{},dark:{}\n",
        OVERRIDE, themes.light, themes.dark
    )
}

/// `key = value` assignments in load order.
pub struct ConfigText {
    entries: Vec<(String, String)>,
}

fn user_config_paths() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    vec![
        xdg.join("ghostty/config"),
        home.join("Library/Application Support/com.mitchellh.ghostty/config"),
    ]
}

/// Files layered after the user's: Flaude's `extra_config`, then (debug builds only) the
/// `FLAUDE_GHOSTTY_EXTRA_CONFIG` test override.
pub fn extra_paths(extra: Option<&Path>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = extra.map(Path::to_path_buf).into_iter().collect();
    if cfg!(debug_assertions)
        && let Some(path) = std::env::var_os("FLAUDE_GHOSTTY_EXTRA_CONFIG")
    {
        paths.push(PathBuf::from(path));
    }
    paths
}

/// Every config file that can affect the result, in load order.
pub fn config_paths(extra: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = user_config_paths();
    paths.extend(extra_paths(extra));
    paths
}

fn parse_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    let value = value.trim().trim_matches('"');
    Some((key.trim().to_string(), value.to_string()))
}

impl ConfigText {
    /// The layers as the user wrote them: Flaude's defaults, the user's Ghostty files,
    /// then `extra_config`. Flaude's own override layer is deliberately not included, so
    /// the theme resolution reads the user's `theme` spec instead of Flaude's previous
    /// output (SPEC §3.14.4); the override only sets `title` and `theme`, neither of which
    /// the text readers need.
    pub fn load(extra: Option<&Path>) -> ConfigText {
        let mut entries = Vec::new();
        Self::append(&mut entries, DEFAULTS);
        for path in config_paths(extra) {
            if let Ok(text) = std::fs::read_to_string(path) {
                Self::append(&mut entries, &text);
            }
        }
        ConfigText { entries }
    }

    /// Layer `layers` in order (the pure form of [`load`], for tests).
    #[cfg(test)]
    fn layered(layers: &[&str]) -> ConfigText {
        let mut entries = Vec::new();
        for text in layers {
            Self::append(&mut entries, text);
        }
        ConfigText { entries }
    }

    fn append(entries: &mut Vec<(String, String)>, text: &str) {
        entries.extend(text.lines().filter_map(parse_line));
    }

    #[cfg(test)]
    fn from_text(text: &str) -> ConfigText {
        let mut entries = Vec::new();
        Self::append(&mut entries, text);
        ConfigText { entries }
    }

    /// The last assignment of `key`.
    pub fn last(&self, key: &str) -> Option<&str> {
        let found = self.entries.iter().rev().find(|(k, _)| k == key);
        found.map(|(_, value)| value.as_str())
    }

    /// The primary (first) value of a repeatable key; an empty assignment resets the list.
    pub fn primary(&self, key: &str) -> Option<&str> {
        let mut primary = None;
        for (entry_key, value) in &self.entries {
            if entry_key != key {
                continue;
            }
            if value.is_empty() {
                primary = None;
            } else if primary.is_none() {
                primary = Some(value.as_str());
            }
        }
        primary
    }

    /// Top padding in points: `window-padding-y = 12` or `= 12,8`.
    pub fn padding_y(&self) -> Option<f64> {
        let value = self.last("window-padding-y")?;
        let first = value.split(',').next()?;
        first.trim().parse::<f64>().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_assignments_win() {
        let text = ConfigText::from_text("window-padding-y = 12\nwindow-padding-y = 4,8\n");
        assert_eq!(text.padding_y(), Some(4.0));
    }

    #[test]
    fn primary_font_is_first_and_quotes_are_stripped() {
        let text = ConfigText::from_text("font-family = \"JetBrains Mono\"\nfont-family = Menlo\n");
        assert_eq!(text.primary("font-family"), Some("JetBrains Mono"));
    }

    #[test]
    fn empty_value_resets_repeatable_keys() {
        let text = ConfigText::from_text("font-family = A\nfont-family =\nfont-family = B\n");
        assert_eq!(text.primary("font-family"), Some("B"));
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let text = ConfigText::from_text("# note\n\nfont-size = 14\n");
        assert_eq!(text.last("font-size"), Some("14"));
        assert_eq!(text.last("missing"), None);
    }

    #[test]
    fn the_user_theme_spec_is_read_without_flaudes_override() {
        // Flaude's override pins `theme = light:L,dark:D`; the text reader must still see
        // the user's own spec underneath it, or the resolution would read its own output.
        let layers = [DEFAULTS, "theme = Catppuccin Mocha\n", OVERRIDE];
        let text = ConfigText::layered(&layers);
        let spec = text.primary("theme").unwrap_or_default();
        assert_eq!(spec, "Catppuccin Mocha");
    }

    #[test]
    fn the_override_resets_a_static_title_after_the_users_files() {
        // The order `load` uses: defaults, the user's Ghostty files, extra_config, override.
        let layers = [
            DEFAULTS,
            "title = \"{tab}\"\nfont-family = \"JetBrains Mono\"\n",
            "title = \"extra\"\n",
            OVERRIDE,
        ];
        let text = ConfigText::layered(&layers);
        // An empty value resets `title` to its default (unset); other keys are untouched.
        assert_eq!(text.last("title"), Some(""));
        assert_eq!(text.primary("font-family"), Some("JetBrains Mono"));
        // Without the override the user's static title wins, exactly the bug.
        let without = ConfigText::layered(&layers[..3]);
        assert_eq!(without.last("title"), Some("extra"));
    }
}
