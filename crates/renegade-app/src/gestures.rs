//! Settings › Gestures (D174): mouse gestures and what each one does, kept as JSON in the
//! `shell.gestures` setting. The engine reads the strokes (renegade_engine::gesture).

use std::collections::BTreeMap;

use renegade_engine::gesture;
use serde_json::{Value, json};

/// The action of the up stroke: open the link it began on in a background tab, else scroll to
/// the top. Only a gesture has it: a key has no link under it.
pub const LINK_OR_TOP: &str = "linkOrTop";

/// Vivaldi's gestures, with our command names.
const DEFAULTS: [(&str, &str); 11] = [
    ("L", "back"),
    ("R", "forward"),
    ("UD", "reload"),
    ("DR", "closeTab"),
    ("D", "newTab"),
    ("U", LINK_OR_TOP),
    ("LU", "reopenClosed"),
    ("RU", "nextTab"),
    ("LD", "previousTab"),
    ("UL", "stop"),
    ("DU", "duplicate"),
];

/// The distances Settings offers, in DIP: high, medium and low sensitivity.
pub const DISTANCES: [u32; 3] = [16, 30, 50];

#[derive(Clone, Debug, PartialEq)]
pub struct Gestures {
    pub on: bool,
    pub trail: bool,
    pub alt_left: bool,
    pub rocker: bool,
    pub wheel: bool,
    pub distance: u32,
    /// Moves ("UD") → action (a shortcut's name, or [`LINK_OR_TOP`]).
    pub map: BTreeMap<String, String>,
}

impl Default for Gestures {
    fn default() -> Self {
        Self {
            on: true,
            trail: true,
            alt_left: false,
            rocker: false,
            wheel: false,
            distance: DISTANCES[1],
            map: (DEFAULTS.iter())
                .map(|(m, a)| ((*m).to_owned(), (*a).to_owned()))
                .collect(),
        }
    }
}

impl Gestures {
    /// What the setting or the settings page says; what is missing is the default, what is
    /// wrong is left out. `known` says which actions exist.
    pub fn from_value(value: &Value, known: impl Fn(&str) -> bool) -> Self {
        let default = Self::default();
        let flag = |name: &str, or: bool| value[name].as_bool().unwrap_or(or);
        let map = match value["map"].as_object() {
            Some(map) => (map.iter())
                .filter_map(|(moves, action)| Some((moves, action.as_str()?)))
                .filter(|(moves, action)| gesture::valid(moves) && known(action))
                .map(|(moves, action)| (moves.clone(), action.to_owned()))
                .collect(),
            None => default.map,
        };
        Self {
            on: flag("on", default.on),
            trail: flag("trail", default.trail),
            alt_left: flag("altLeft", default.alt_left),
            rocker: flag("rocker", default.rocker),
            wheel: flag("wheel", default.wheel),
            distance: (value["distance"].as_u64())
                .map_or(default.distance, |d| d.clamp(8, 100) as u32),
            map,
        }
    }

    pub fn from_text(text: &str, known: impl Fn(&str) -> bool) -> Self {
        let value = serde_json::from_str(text).unwrap_or(Value::Null);
        Self::from_value(&value, known)
    }

    pub fn to_value(&self) -> Value {
        json!({
            "on": self.on,
            "trail": self.trail,
            "altLeft": self.alt_left,
            "rocker": self.rocker,
            "wheel": self.wheel,
            "distance": self.distance,
            "map": self.map,
        })
    }

    /// What the engine is told; `label` names each action.
    pub fn setup(&self, label: impl Fn(&str) -> String) -> gesture::GestureSetup {
        gesture::GestureSetup {
            on: self.on,
            trail: self.trail,
            alt_left: self.alt_left,
            rocker: self.rocker,
            wheel: self.wheel,
            distance: self.distance,
            names: (self.map.iter())
                .map(|(moves, action)| (moves.clone(), label(action)))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(action: &str) -> bool {
        action != "nothing"
    }

    #[test]
    fn nothing_kept_is_vivaldis_gestures() {
        let gestures = Gestures::from_text("", known);
        assert_eq!(gestures, Gestures::default());
        assert!(gestures.on && gestures.trail && !gestures.rocker && !gestures.wheel);
        assert_eq!(gestures.map["UD"], "reload");
        assert_eq!(gestures.map["U"], LINK_OR_TOP);
        assert_eq!(gestures.map.len(), 11);
        assert_eq!(Gestures::from_text("not json", known), Gestures::default());
    }

    #[test]
    fn settings_round_trip_and_what_is_wrong_is_left_out() {
        let mut gestures = Gestures {
            rocker: true,
            distance: 16,
            ..Gestures::default()
        };
        gestures.map.remove("DU");
        let text = gestures.to_value().to_string();
        assert_eq!(Gestures::from_text(&text, known), gestures);
        let odd = json!({
            "on": false,
            "distance": 5000,
            "map": { "UU": "back", "UX": "back", "": "back", "L": "nothing", "R": 3, "DL": "find" },
        });
        let read = Gestures::from_value(&odd, known);
        assert!(!read.on && read.trail);
        assert_eq!(read.distance, 100);
        assert_eq!(read.map, BTreeMap::from([("DL".into(), "find".into())]));
        // An empty list stays empty: every gesture removed is not the defaults back.
        let none = Gestures::from_value(&json!({ "map": {} }), known);
        assert!(none.map.is_empty());
    }

    #[test]
    fn the_engine_is_told_each_gestures_name() {
        let setup = Gestures::default().setup(|action| action.to_uppercase());
        assert!(setup.on);
        assert_eq!(setup.distance, 30);
        assert!(setup.names.contains(&("L".to_owned(), "BACK".to_owned())));
    }
}
