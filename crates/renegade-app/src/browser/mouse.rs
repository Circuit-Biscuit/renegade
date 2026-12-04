//! Mouse gestures (D174, docs/specs/experience.md, Mouse gestures): what a gesture the engine saw
//! does, and Settings › Gestures. The engine reads the strokes from the real mouse; a gesture
//! runs a shortcut's command, so anything a key can do a gesture can.

use super::{Asked, GESTURES, REBINDABLE, State, pages};
use crate::gestures::{DISTANCES, Gestures, LINK_OR_TOP};
use renegade_engine::{Engine, ViewId, gesture::Gesture};
use serde_json::{Value, json};

/// An action a gesture can have: a shortcut's command, or the up stroke's link-or-top.
pub(super) fn known(action: &str) -> bool {
    action == LINK_OR_TOP || REBINDABLE.iter().any(|r| r.0 == action)
}

/// What Settings and the label near the pointer call `action`.
fn label(action: &str) -> String {
    match action {
        LINK_OR_TOP => "Link in a background tab, else to the top".to_owned(),
        _ => (REBINDABLE.iter().find(|r| r.0 == action))
            .map_or(action, |r| r.1)
            .to_owned(),
    }
}

/// The link the stroke began on, else the page goes to its top. Runs in the page's world, so
/// the page could answer anything: only an http(s) address is opened, as a link it shows would.
fn link_or_top(at: (i32, i32)) -> String {
    format!(
        "(() => {{ const a = document.elementFromPoint({}, {})?.closest('a[href]'); \
         if (a) return a.href; scrollTo({{ top: 0, behavior: 'smooth' }}); return null; }})()",
        at.0, at.1
    )
}

impl<E: Engine> State<E> {
    /// The engine learns the gestures and their names (at start, and after each change).
    pub(super) fn push_gestures(&self) {
        self.engine.set_gestures(self.gestures.setup(label));
    }

    pub(super) fn gesture(&mut self, view: ViewId, gesture: Gesture) {
        let action = match gesture {
            Gesture::Stroke { moves, at } => {
                // Settings › Gestures waits for one: the stroke drawn there is the new gesture.
                let on_settings = (self.tabs.iter())
                    .any(|t| t.view == view && pages::is_page(&t.url, "settings"));
                if let Some(action) = self.recording_gesture.take_if(|_| on_settings) {
                    self.gestures.map.insert(moves, action);
                    return self.save_gestures();
                }
                match self.gestures.map.get(&moves) {
                    Some(action) if action == LINK_OR_TOP => {
                        let params =
                            json!({ "expression": link_or_top(at), "returnByValue": true });
                        let params = params.to_string();
                        let id = self.engine.devtools(view, "Runtime.evaluate", &params);
                        self.asked.insert(id, Asked::GestureLink(view));
                        return;
                    }
                    Some(action) => action.clone(),
                    None => return,
                }
            }
            Gesture::RockerBack => "back".to_owned(),
            Gesture::RockerForward => "forward".to_owned(),
            Gesture::Wheel { down: true } => "nextTab".to_owned(),
            Gesture::Wheel { down: false } => "previousTab".to_owned(),
        };
        // ponytail: acts on the showing tab, as a key does; in split view that is the one last
        // clicked, not necessarily the one drawn on.
        let Some(command) = REBINDABLE.iter().find(|r| r.0 == action).map(|r| r.2) else {
            return;
        };
        self.close_cancelled();
        self.run(command, view);
        self.changed();
    }

    /// The page answered where the up stroke began: a link opens behind, after its tab.
    pub(super) fn gesture_link(&mut self, view: ViewId, result: Result<String, String>) {
        let answer: Value = (result.ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let Some(url) = answer["result"]["value"].as_str() else {
            return;
        };
        let web = url.starts_with("https://") || url.starts_with("http://");
        let Some(persona) = self.tab_ref(view).map(|t| t.persona.clone()) else {
            return;
        };
        if web {
            self.open_from(view, url.to_owned(), persona, true);
            self.changed();
        }
    }

    fn save_gestures(&mut self) {
        let text = self.gestures.to_value().to_string();
        self.store.set(GESTURES, &text);
        self.push_gestures();
    }

    /// Settings › Gestures: the options, each gesture, the actions to pick from.
    pub(super) fn gesture_list(&self) -> Value {
        let mut list = self.gestures.to_value();
        let names = (REBINDABLE.iter().map(|r| r.0)).chain([LINK_OR_TOP]);
        let actions: Vec<Value> = names
            .map(|name| json!({ "name": name, "label": label(name) }))
            .collect();
        list["actions"] = actions.into();
        list["distances"] = json!(DISTANCES);
        list["recording"] = json!(self.recording_gesture);
        list
    }

    /// Everything Settings › Gestures shows, changed at once (a missing list: the defaults).
    pub(super) fn set_gestures(&mut self, body: &Value) -> Value {
        self.gestures = Gestures::from_value(body, known);
        self.recording_gesture = None;
        self.save_gestures();
        self.gesture_list()
    }

    /// The next stroke drawn on the settings page is a gesture for `action`; no action stops
    /// waiting.
    pub(super) fn record_gesture(&mut self, body: &Value) -> Value {
        let action = body["action"].as_str().filter(|a| known(a));
        self.recording_gesture = action.map(str::to_owned);
        self.gesture_list()
    }
}
