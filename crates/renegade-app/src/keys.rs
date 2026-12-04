//! Rebound shortcuts (Settings › Shortcuts): the one key a command takes in place of its own.

use std::collections::BTreeMap;

use renegade_engine::Key;

/// Command name → its key, kept as JSON in the `shortcuts` setting.
#[derive(Debug, Default, PartialEq)]
pub struct Bindings(BTreeMap<String, Key>);

impl Bindings {
    /// What the setting keeps; anything unreadable in it is left out.
    pub fn from_text(text: &str) -> Self {
        let map: BTreeMap<String, (u16, bool, bool, bool)> =
            serde_json::from_str(text).unwrap_or_default();
        let keys = map.into_iter().map(|(name, (code, ctrl, shift, alt))| {
            let key = Key {
                code,
                ctrl,
                shift,
                alt,
            };
            (name, key)
        });
        Self(keys.filter(|(_, key)| bindable(*key)).collect())
    }

    pub fn to_text(&self) -> String {
        let map: BTreeMap<&str, (u16, bool, bool, bool)> = (self.0.iter())
            .map(|(name, k)| (name.as_str(), (k.code, k.ctrl, k.shift, k.alt)))
            .collect();
        serde_json::to_string(&map).unwrap_or_default()
    }

    pub fn get(&self, name: &str) -> Option<Key> {
        self.0.get(name).copied()
    }

    /// The command `key` was given to.
    pub fn name_of(&self, key: Key) -> Option<&str> {
        self.0
            .iter()
            .find(|(_, k)| **k == key)
            .map(|(n, _)| n.as_str())
    }

    /// `name` takes `key`; a command that had it loses it (back to its own keys).
    pub fn set(&mut self, name: &str, key: Key) {
        self.0.retain(|_, k| *k != key);
        self.0.insert(name.to_owned(), key);
    }

    pub fn reset(&mut self, name: &str) {
        self.0.remove(name);
    }
}

/// A key a shortcut can be: with Ctrl or Alt, or a function key; never a modifier alone.
pub fn bindable(key: Key) -> bool {
    let function = (0x70..=0x87).contains(&key.code);
    let modifier = matches!(key.code, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5);
    !modifier && (key.ctrl || key.alt || function)
}

/// "Ctrl+Shift+N", as Settings shows it.
pub fn label(key: Key) -> String {
    let mut text = String::new();
    for (on, name) in [
        (key.ctrl, "Ctrl+"),
        (key.alt, "Alt+"),
        (key.shift, "Shift+"),
    ] {
        if on {
            text.push_str(name);
        }
    }
    let code = key.code;
    let name = match code {
        0x30..=0x39 | 0x41..=0x5A => char::from(code as u8).to_string(),
        0x70..=0x87 => format!("F{}", code - 0x6F),
        0x60..=0x69 => format!("Num {}", code - 0x60),
        _ => match code {
            0x08 => "Backspace",
            0x09 => "Tab",
            0x0D => "Enter",
            0x20 => "Space",
            0x21 => "PgUp",
            0x22 => "PgDn",
            0x23 => "End",
            0x24 => "Home",
            0x25 => "Left",
            0x26 => "Up",
            0x27 => "Right",
            0x28 => "Down",
            0x2D => "Insert",
            0x2E => "Delete",
            0x6A => "Num *",
            0x6B => "Num +",
            0x6D => "Num -",
            0x6F => "Num /",
            0xBA => ";",
            0xBB => "+",
            0xBC => ",",
            0xBD => "-",
            0xBE => ".",
            0xBF => "/",
            0xC0 => "`",
            0xDB => "[",
            0xDC => "\\",
            0xDD => "]",
            0xDE => "'",
            _ => return format!("{text}key {code}"),
        }
        .to_owned(),
    };
    text + &name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: u16, ctrl: bool, shift: bool, alt: bool) -> Key {
        Key {
            code,
            ctrl,
            shift,
            alt,
        }
    }

    #[test]
    fn bindings_round_trip_and_a_key_has_one_command() {
        let mut bindings = Bindings::default();
        let ctrl_j = key(0x4A, true, false, false);
        bindings.set("newTab", ctrl_j);
        bindings.set("find", key(0x72, false, false, false));
        let again = Bindings::from_text(&bindings.to_text());
        assert_eq!(again, bindings);
        assert_eq!(again.name_of(ctrl_j), Some("newTab"));
        // Given to another command, the key leaves the first.
        bindings.set("closeTab", ctrl_j);
        assert_eq!(bindings.get("newTab"), None);
        assert_eq!(bindings.name_of(ctrl_j), Some("closeTab"));
        bindings.reset("closeTab");
        assert_eq!(bindings.name_of(ctrl_j), None);
        // Typing keys are never kept, whatever the setting says.
        assert_eq!(
            Bindings::from_text(r#"{"newTab":[65,false,false,false]}"#).get("newTab"),
            None
        );
        assert_eq!(Bindings::from_text("not json"), Bindings::default());
    }

    #[test]
    fn keys_are_named_as_on_the_keyboard() {
        assert_eq!(label(key(0x4E, true, true, false)), "Ctrl+Shift+N");
        assert_eq!(label(key(0x75, false, true, false)), "Shift+F6");
        assert_eq!(label(key(0x22, true, false, false)), "Ctrl+PgDn");
        assert_eq!(label(key(0x44, false, false, true)), "Alt+D");
        assert!(bindable(key(0x7A, false, false, false)));
        assert!(!bindable(key(0x41, false, true, false)));
        assert!(!bindable(key(0x11, true, false, false)));
    }
}
