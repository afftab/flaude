//! Keyboard shortcuts for the §6.5 app actions: defaults plus `[keybinds]` overrides.
//!
//! Pure parsing (no AppKit): a shortcut such as `cmd+shift+t` becomes a [`Shortcut`] whose key
//! string is what `NSMenuItem.keyEquivalent` expects.

use std::collections::BTreeMap;

/// Modifier set of a shortcut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// The `keyEquivalent` string (a single character; arrows use function-key characters).
    pub key: String,
    pub mods: Mods,
}

/// Action id and its default shortcut, in menu order. Ids are the `[keybinds]` keys.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("new_tab", "cmd+t"),
    ("new_tab_in_directory", "cmd+shift+t"),
    ("close_tab", "cmd+w"),
    ("close_window", "cmd+shift+w"),
    ("rename_tab", "cmd+shift+r"),
    ("pin_tab", "cmd+opt+p"),
    ("next_tab", "ctrl+tab"),
    ("next_tab_alt", "cmd+shift+]"),
    ("previous_tab", "ctrl+shift+tab"),
    ("previous_tab_alt", "cmd+shift+["),
    ("jump_needs_input", "cmd+j"),
    ("move_tab_up", "cmd+opt+up"),
    ("move_tab_down", "cmd+opt+down"),
    ("toggle_sidebar", "cmd+b"),
    ("activity", "cmd+opt+m"),
    ("clear_screen", "cmd+k"),
    ("find", "cmd+f"),
    ("find_next", "cmd+g"),
    ("find_previous", "cmd+shift+g"),
    ("open_config", "cmd+,"),
    ("increase_font", "cmd++"),
    ("decrease_font", "cmd+-"),
    ("reset_font", "cmd+0"),
];

/// Function-key characters used by AppKit for arrow keys.
const UP_ARROW: &str = "\u{F700}";
const DOWN_ARROW: &str = "\u{F701}";
const LEFT_ARROW: &str = "\u{F702}";
const RIGHT_ARROW: &str = "\u{F703}";

/// Named keys and the characters AppKit's menu matching expects for them.
const KEY_NAMES: &[(&str, &str)] = &[
    ("tab", "\t"),
    ("return", "\r"),
    ("enter", "\r"),
    ("space", " "),
    ("escape", "\u{1b}"),
    ("esc", "\u{1b}"),
    ("backspace", "\u{8}"),
    ("up", UP_ARROW),
    ("down", DOWN_ARROW),
    ("left", LEFT_ARROW),
    ("right", RIGHT_ARROW),
    ("plus", "+"),
    ("minus", "-"),
    ("comma", ","),
    ("period", "."),
];

fn key_for_name(name: &str) -> Option<String> {
    for (key, characters) in KEY_NAMES {
        if *key == name {
            return Some((*characters).to_string());
        }
    }
    let mut chars = name.chars();
    let single = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(single.to_lowercase().collect())
}

impl Shortcut {
    /// Parse `cmd+shift+t`. The last `+`-separated token is the key; `cmd++` means ⌘ and `+`.
    /// A shortcut without ⌘ or ⌃ is refused: a bare key or `shift`/`opt` alone would fire on
    /// ordinary typing (`new_tab = "t"` would open a tab on every "t").
    pub fn parse(text: &str) -> Option<Shortcut> {
        let shortcut = Self::parse_any(text)?;
        (shortcut.mods.command || shortcut.mods.control).then_some(shortcut)
    }

    fn parse_any(text: &str) -> Option<Shortcut> {
        let lowered = text.trim().to_lowercase();
        let (modifier_text, key_text) = match lowered.strip_suffix("++") {
            Some(rest) => (rest.to_string(), "+".to_string()),
            None => {
                let (head, tail) = lowered.rsplit_once('+')?;
                (head.to_string(), tail.to_string())
            }
        };
        let mut mods = Mods::default();
        for token in modifier_text.split('+').filter(|token| !token.is_empty()) {
            match token {
                "cmd" | "command" | "super" => mods.command = true,
                "shift" => mods.shift = true,
                "opt" | "option" | "alt" => mods.option = true,
                "ctrl" | "control" => mods.control = true,
                _ => return None,
            }
        }
        let key = key_for_name(&key_text)?;
        Some(Shortcut { key, mods })
    }
}

/// Resolved shortcuts for every action.
#[derive(Clone, Debug)]
pub struct Keybinds {
    shortcuts: BTreeMap<String, Shortcut>,
    /// Overrides that could not be used (unknown action or unparsable shortcut).
    pub problems: Vec<String>,
}

impl Keybinds {
    pub fn resolve(overrides: &BTreeMap<String, String>) -> Keybinds {
        let mut shortcuts = BTreeMap::new();
        for (action, default) in DEFAULTS {
            let shortcut = Shortcut::parse(default).expect("default shortcuts are valid");
            shortcuts.insert((*action).to_string(), shortcut);
        }
        let mut problems = Vec::new();
        for (action, text) in overrides {
            if !shortcuts.contains_key(action) {
                problems.push(format!("keybinds: unknown action `{action}`"));
                continue;
            }
            match Shortcut::parse(text) {
                Some(shortcut) => {
                    shortcuts.insert(action.clone(), shortcut);
                }
                None => problems.push(format!("keybinds: cannot parse `{text}` for `{action}`")),
            }
        }
        Keybinds {
            shortcuts,
            problems,
        }
    }

    pub fn get(&self, action: &str) -> &Shortcut {
        self.shortcuts
            .get(action)
            .unwrap_or_else(|| panic!("no shortcut for action `{action}`"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modifiers_and_keys() {
        let shortcut = Shortcut::parse("cmd+shift+t").unwrap();
        assert_eq!(shortcut.key, "t");
        assert!(shortcut.mods.command && shortcut.mods.shift && !shortcut.mods.option);
        let tab = Shortcut::parse("ctrl+shift+tab").unwrap();
        assert_eq!(tab.key, "\t");
        assert!(tab.mods.control && tab.mods.shift);
        assert_eq!(Shortcut::parse("cmd+opt+up").unwrap().key, UP_ARROW);
    }

    #[test]
    fn plus_and_punctuation() {
        assert_eq!(Shortcut::parse("cmd++").unwrap().key, "+");
        assert_eq!(Shortcut::parse("cmd+-").unwrap().key, "-");
        assert_eq!(Shortcut::parse("cmd+,").unwrap().key, ",");
        assert_eq!(Shortcut::parse("cmd+shift+]").unwrap().key, "]");
    }

    #[test]
    fn rejects_garbage() {
        assert!(Shortcut::parse("cmd+bogus+t").is_none());
        assert!(Shortcut::parse("t").is_none());
        assert!(Shortcut::parse("cmd+toolong").is_none());
    }

    #[test]
    fn a_shortcut_needs_command_or_control() {
        // `+a` parsed as the key "a" with no modifier, and `t` likewise: typing would
        // trigger the action
        for text in ["+a", "a", "shift+t", "opt+x", "shift+opt+a"] {
            assert!(Shortcut::parse(text).is_none(), "{text:?} must be refused");
        }
        assert!(Shortcut::parse("ctrl+a").is_some());
        assert!(Shortcut::parse("shift+cmd+t").is_some());
    }

    #[test]
    fn an_override_without_command_or_control_keeps_the_default() {
        let mut overrides = BTreeMap::new();
        overrides.insert("new_tab".to_string(), "+t".to_string());
        let keybinds = Keybinds::resolve(&overrides);
        assert_eq!(keybinds.get("new_tab").key, "t");
        assert!(keybinds.get("new_tab").mods.command);
        assert_eq!(keybinds.problems.len(), 1);
        assert!(keybinds.problems[0].contains("new_tab"));
    }

    #[test]
    fn defaults_cover_every_action_and_overrides_apply() {
        let mut overrides = BTreeMap::new();
        overrides.insert("new_tab".to_string(), "cmd+n".to_string());
        overrides.insert("nope".to_string(), "cmd+x".to_string());
        overrides.insert("close_tab".to_string(), "garbage".to_string());
        let keybinds = Keybinds::resolve(&overrides);
        assert_eq!(keybinds.get("new_tab").key, "n");
        assert_eq!(
            keybinds.get("close_tab").key,
            "w",
            "bad override keeps the default"
        );
        assert_eq!(keybinds.problems.len(), 2);
        for (action, _) in DEFAULTS {
            keybinds.get(action);
        }
    }
}
