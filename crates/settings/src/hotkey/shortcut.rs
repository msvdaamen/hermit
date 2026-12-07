//! A key combination that opens the launcher, where Hermit registers it
//! itself (macOS, Windows): as the user records it, as the settings file
//! keeps it, and as it is shown.

use std::fmt;
use std::str::FromStr;

use gpui_kit::{Keystroke, SharedString};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// One non-modifier key and the modifiers held with it, such as Alt+Space.
///
/// Written in the settings file as GPUI writes keystrokes, modifiers first:
/// `alt-space`, `ctrl-shift-k`. `super` is Command on macOS and the Windows
/// key on Windows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
    control: bool,
    alt: bool,
    shift: bool,
    /// Command on macOS, the Windows key on Windows.
    platform: bool,
    /// The key, by GPUI's name for it: `space`, `k`, `f5`, `up`.
    key: String,
}

/// Why a keystroke cannot be a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordError {
    /// Only modifiers so far: the user is still pressing the shortcut.
    Incomplete,
    /// No Control, Alt (Option) or Command (Windows key) held, so the
    /// shortcut would take a key away from typing.
    NeedsModifier,
    /// A key the system cannot register as a global shortcut.
    UnsupportedKey,
}

impl RecordError {
    /// What to tell the user, or `None` while they are still pressing keys.
    pub fn message(self) -> Option<&'static str> {
        match self {
            Self::Incomplete => None,
            Self::NeedsModifier if cfg!(target_os = "macos") => {
                Some("Hold Control, Option or Command with the key.")
            }
            Self::NeedsModifier => Some("Hold Ctrl, Alt or the Windows key with the key."),
            Self::UnsupportedKey => Some("That key can't be used. Try a letter, number or Space."),
        }
    }
}

impl Shortcut {
    /// Option+Space on macOS and Alt+Space on Windows, as Raycast uses. On
    /// Windows this takes over the window menu shortcut, as PowerToys Run does.
    pub fn default_hotkey() -> Self {
        Self {
            control: false,
            alt: true,
            shift: false,
            platform: false,
            key: "space".to_owned(),
        }
    }

    /// The shortcut a keystroke the user pressed would make.
    pub fn from_keystroke(keystroke: &Keystroke) -> Result<Self, RecordError> {
        let key = keystroke.key.to_lowercase();
        if is_modifier(&key) {
            return Err(RecordError::Incomplete);
        }
        let modifiers = keystroke.modifiers;
        if !(modifiers.control || modifiers.alt || modifiers.platform) {
            return Err(RecordError::NeedsModifier);
        }
        if key_token(&key).is_none() {
            return Err(RecordError::UnsupportedKey);
        }
        Ok(Self {
            control: modifiers.control,
            alt: modifiers.alt,
            shift: modifiers.shift,
            platform: modifiers.platform,
            key,
        })
    }

    /// The keys to show, one keycap each, in the platform's order and
    /// notation: `⌥` `Space` on macOS, `Alt` `Space` elsewhere.
    pub fn keys(&self) -> Vec<SharedString> {
        let mac = cfg!(target_os = "macos");
        let mut keys = Vec::with_capacity(5);
        // macOS orders modifiers ⌃⌥⇧⌘; Windows writes Ctrl+Alt+Shift+Win.
        let modifiers = [
            (self.control, if mac { "⌃" } else { "Ctrl" }),
            (self.alt, if mac { "⌥" } else { "Alt" }),
            (self.shift, if mac { "⇧" } else { "Shift" }),
            (
                self.platform,
                if mac {
                    "⌘"
                } else if cfg!(target_os = "windows") {
                    "Win"
                } else {
                    "Super"
                },
            ),
        ];
        keys.extend(
            modifiers
                .into_iter()
                .filter(|(held, _)| *held)
                .map(|(_, label)| SharedString::from(label)),
        );
        keys.push(key_label(&self.key, mac).into());
        keys
    }

    /// The shortcut in the `global-hotkey` crate's notation, such as
    /// `alt+Space`, which its `HotKey` parses.
    #[cfg(any(target_os = "macos", target_os = "windows", test))]
    pub fn hotkey_spec(&self) -> String {
        let mut spec = String::new();
        for (held, token) in [
            (self.control, "control+"),
            (self.alt, "alt+"),
            (self.shift, "shift+"),
            (self.platform, "super+"),
        ] {
            if held {
                spec.push_str(token);
            }
        }
        spec.push_str(&key_token(&self.key).expect("a shortcut's key is supported"));
        spec
    }
}

impl fmt::Display for Shortcut {
    /// Writes the settings file's notation, such as `alt-space`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, prefix) in [
            (self.control, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
            (self.platform, "super-"),
        ] {
            if held {
                f.write_str(prefix)?;
            }
        }
        f.write_str(&self.key)
    }
}

/// A shortcut in the settings file that Hermit cannot use.
#[derive(Debug, PartialEq, Eq)]
pub struct ParseShortcutError(String);

impl fmt::Display for ParseShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "“{}” is not a shortcut Hermit can use", self.0)
    }
}

impl std::error::Error for ParseShortcutError {}

impl FromStr for Shortcut {
    type Err = ParseShortcutError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut shortcut = Self {
            control: false,
            alt: false,
            shift: false,
            platform: false,
            key: String::new(),
        };
        // Modifiers are prefixes, so a key that is itself `-` still parses.
        let mut rest = text;
        loop {
            let held = if let Some(after) = rest.strip_prefix("ctrl-") {
                rest = after;
                &mut shortcut.control
            } else if let Some(after) = rest.strip_prefix("alt-") {
                rest = after;
                &mut shortcut.alt
            } else if let Some(after) = rest.strip_prefix("shift-") {
                rest = after;
                &mut shortcut.shift
            } else if let Some(after) = rest.strip_prefix("super-") {
                rest = after;
                &mut shortcut.platform
            } else {
                break;
            };
            *held = true;
        }
        let has_modifier = shortcut.control || shortcut.alt || shortcut.platform;
        if !has_modifier || key_token(rest).is_none() {
            return Err(ParseShortcutError(text.to_owned()));
        }
        shortcut.key = rest.to_owned();
        Ok(shortcut)
    }
}

impl Serialize for Shortcut {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Shortcut {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// GPUI's names for modifier keys pressed on their own.
fn is_modifier(key: &str) -> bool {
    matches!(
        key,
        "shift" | "control" | "ctrl" | "alt" | "platform" | "cmd" | "super" | "win" | "function"
    )
}

/// The `global-hotkey` crate's name for a key GPUI names `key`, or `None`
/// for a key Hermit does not register.
fn key_token(key: &str) -> Option<String> {
    let named = match key {
        "space" => "Space",
        "enter" => "Enter",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "escape" => "Escape",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "`" | "-" | "=" | "[" | "]" | "\\" | ";" | "'" | "," | "." | "/" => key,
        _ => {
            let mut chars = key.chars();
            return match (chars.next(), chars.as_str()) {
                (Some(c), "") if c.is_ascii_lowercase() || c.is_ascii_digit() => {
                    Some(c.to_ascii_uppercase().to_string())
                }
                (Some('f'), number) => number
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=24).contains(n))
                    .map(|n| format!("F{n}")),
                _ => None,
            };
        }
    };
    Some(named.to_owned())
}

/// How a key's keycap reads.
fn key_label(key: &str, mac: bool) -> String {
    let label = match key {
        "space" => "Space",
        "enter" if mac => "↩",
        "enter" => "Enter",
        "tab" if mac => "⇥",
        "tab" => "Tab",
        "backspace" if mac => "⌫",
        "backspace" => "Backspace",
        "delete" if mac => "⌦",
        "delete" => "Delete",
        "insert" => "Insert",
        "escape" if mac => "⎋",
        "escape" => "Esc",
        "home" => "Home",
        "end" => "End",
        "pageup" => "Page Up",
        "pagedown" => "Page Down",
        "up" => "↑",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        _ => return key.to_uppercase(),
    };
    label.to_owned()
}

#[cfg(test)]
mod tests {
    use gpui_kit::Keystroke;

    use super::{RecordError, Shortcut};

    fn record(keystroke: &'static str) -> Result<Shortcut, RecordError> {
        Shortcut::from_keystroke(&Keystroke::parse(keystroke).unwrap())
    }

    #[test]
    fn the_default_is_alt_space() {
        assert_eq!(Shortcut::default_hotkey().to_string(), "alt-space");
        assert_eq!(Shortcut::default_hotkey().hotkey_spec(), "alt+Space");
    }

    #[test]
    fn records_a_key_with_modifiers() {
        let shortcut = record("ctrl-shift-k").unwrap();
        assert_eq!(shortcut.to_string(), "ctrl-shift-k");
        assert_eq!(shortcut.hotkey_spec(), "control+shift+K");
    }

    #[test]
    fn records_the_platform_modifier_as_super() {
        let shortcut = record("cmd-space").unwrap();
        assert_eq!(shortcut.to_string(), "super-space");
        assert_eq!(shortcut.hotkey_spec(), "super+Space");
    }

    #[test]
    fn modifiers_alone_are_not_done_yet() {
        assert_eq!(record("alt"), Err(RecordError::Incomplete));
        assert_eq!(record("shift"), Err(RecordError::Incomplete));
        assert_eq!(RecordError::Incomplete.message(), None);
    }

    #[test]
    fn a_key_needs_a_modifier_other_than_shift() {
        assert_eq!(record("space"), Err(RecordError::NeedsModifier));
        assert_eq!(record("shift-k"), Err(RecordError::NeedsModifier));
        assert!(RecordError::NeedsModifier.message().is_some());
    }

    #[test]
    fn rejects_keys_that_cannot_be_registered() {
        assert_eq!(record("alt-capslock"), Err(RecordError::UnsupportedKey));
        assert_eq!(record("alt-f25"), Err(RecordError::UnsupportedKey));
    }

    #[test]
    fn maps_keys_to_global_hotkey_names() {
        for (keystroke, spec) in [
            ("alt-up", "alt+ArrowUp"),
            ("alt-pagedown", "alt+PageDown"),
            ("alt-f12", "alt+F12"),
            ("alt-7", "alt+7"),
            ("alt-/", "alt+/"),
        ] {
            assert_eq!(record(keystroke).unwrap().hotkey_spec(), spec);
        }
    }

    #[test]
    fn reads_back_what_it_writes() {
        for text in ["alt-space", "ctrl-alt-shift-super-f5", "ctrl--", "alt-,"] {
            let shortcut: Shortcut = text.parse().unwrap();
            assert_eq!(shortcut.to_string(), text);
        }
    }

    #[test]
    fn rejects_text_that_is_not_a_shortcut() {
        for text in [
            "",
            "space",
            "shift-space",
            "alt-",
            "alt-capslock",
            "alt-space-x",
        ] {
            assert!(text.parse::<Shortcut>().is_err(), "{text} parsed");
        }
    }

    #[test]
    fn survives_the_settings_file() {
        let shortcut = record("ctrl-alt-k").unwrap();
        let json = serde_json::to_string(&shortcut).unwrap();
        assert_eq!(json, "\"ctrl-alt-k\"");
        assert_eq!(serde_json::from_str::<Shortcut>(&json).unwrap(), shortcut);
    }

    #[test]
    fn shows_one_keycap_per_key() {
        let keys = record("ctrl-alt-k").unwrap().keys();
        let expected: &[&str] = if cfg!(target_os = "macos") {
            &["⌃", "⌥", "K"]
        } else {
            &["Ctrl", "Alt", "K"]
        };
        assert_eq!(keys, expected);
    }
}
