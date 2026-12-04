//! The nudge card (docs/specs/nudges.md, D152): a card in the panel window, centred over the
//! page, when a tab the user sees goes to a paid product's site in the `nudges` pack. Take me
//! there opens the alternative in the same tab (the site stays one Back away); Continue, Esc or a
//! click on the page closes it. Which products, and when to ask, is `crate::nudges`.

use super::State;
use crate::nudges::{ON, SILENCED};
use renegade_engine::{Engine, ViewId};
use serde_json::{Value, json};

impl<E: Engine> State<E> {
    /// Tab `view` shows, or its page changed while it shows: the card, if its address is a
    /// product's the user has not been asked about this run.
    pub(super) fn nudge(&mut self, view: ViewId) {
        let Some(url) = self
            .tab_mut(view)
            .filter(|t| !t.lazy)
            .map(|t| t.url.clone())
        else {
            return;
        };
        let Some(card) = self.nudges.ask(&url) else {
            return;
        };
        self.card = Some((view, card));
        let page = self.bounds_of(view);
        self.panel.open_centred("nudge", page);
        self.show_pane();
    }

    /// The card's answer: `go` (Take me there) or anything else (Continue), and `never` (Don't
    /// ask again for this product).
    pub(super) fn nudge_rpc(&mut self, command: &str, body: &Value) -> Option<Value> {
        if command != "nudge" {
            return None;
        }
        let Some((view, card)) = self.card.take() else {
            return Some(json!({ "error": "no card" }));
        };
        if body["never"].as_bool() == Some(true)
            && let Some(silenced) = self.nudges.set(&card.nudge.id, false)
        {
            self.store.set(SILENCED, &silenced);
        }
        if body["answer"] == "go" && self.tab_mut(view).is_some() {
            self.engine.navigate(view, &card.nudge.alternative.url);
        }
        self.close_card();
        Some(json!({ "ok": true }))
    }

    /// Closes the panel if the card is what it shows; the page has the keyboard again.
    fn close_card(&mut self) {
        if self.panel.pane() == Some("nudge") {
            self.panel.close(false, std::time::Instant::now());
            self.hide_panel(true);
        }
    }

    /// Settings › Nudges: the master switch (`setNudges`) and a product's (`setNudge`).
    pub(super) fn nudges_settings_rpc(&mut self, command: &str, body: &Value) -> Option<Value> {
        let reply = match (command, body["on"].as_bool()) {
            ("setNudges", Some(on)) => {
                self.nudges.on = on;
                self.store.set(ON, &on);
                json!({ "ok": true })
            }
            ("setNudge", Some(on)) => {
                match self.nudges.set(body["id"].as_str().unwrap_or_default(), on) {
                    Some(silenced) => {
                        self.store.set(SILENCED, &silenced);
                        json!({ "ok": true })
                    }
                    None => json!({ "error": "no such product" }),
                }
            }
            ("setNudges" | "setNudge", None) => json!({ "error": "on must be true or false" }),
            _ => return None,
        };
        Some(reply)
    }
}

#[cfg(test)]
mod tests {
    use crate::browser::State;
    use crate::browser::tests::{rpc_json as rpc, started};
    use crate::nudges::{Nudges, from_pack};
    use renegade_engine::{Call, EngineEvent, FakeEngine};
    use serde_json::json;

    const PACK: &str = r#"{ "nudges": [
        { "id": "editor", "product": "Editor", "hosts": ["paid.test"], "paths": ["/editor*"],
          "alternative": { "name": "FreeEdit", "url": "https://free.test/edit" } }
    ] }"#;

    fn with_pack(state: &mut State<FakeEngine>) {
        state.nudges = Nudges::new(from_pack(PACK).unwrap(), true, "");
    }

    #[test]
    fn a_shown_tab_on_a_product_page_gets_the_card_once() {
        let (fake, browser) = started();
        with_pack(&mut browser.lock());
        let view = browser.lock().active_view().unwrap();
        let go = |url: &str| {
            browser.event(EngineEvent::AddressChanged {
                view,
                url: url.into(),
            })
        };
        fake.take_calls();
        go("https://paid.test/other");
        assert!(browser.lock().card.is_none());
        go("https://www.paid.test/editor/download");
        let calls = fake.take_calls();
        assert!(calls.iter().any(|c| matches!(c, Call::CreatePanel { .. })));
        assert_eq!(browser.lock().panel.pane(), Some("nudge"));
        let ready = rpc(&browser, "panelReady", json!({}));
        assert_eq!(ready["nudge"]["host"], "paid.test");
        assert_eq!(ready["nudge"]["alternative"], "FreeEdit");
        // Take me there: the alternative in the same tab, the card gone.
        rpc(&browser, "nudge", json!({ "answer": "go" }));
        let calls = fake.take_calls();
        let navigated = Call::Navigate(view, "https://free.test/edit".into());
        assert!(calls.contains(&navigated), "{calls:?}");
        assert_eq!(browser.lock().panel.pane(), None);
        // Once a run.
        go("https://paid.test/editor");
        assert!(browser.lock().card.is_none());
    }

    #[test]
    fn a_background_tab_waits_until_it_shows() {
        let (fake, browser) = started();
        with_pack(&mut browser.lock());
        let (first, shown) = {
            let state = browser.lock();
            let shown = state.active_view().unwrap();
            let first = state.tabs.iter().map(|t| t.view).find(|&v| v != shown);
            (first.unwrap(), shown)
        };
        assert_ne!(first, shown);
        browser.event(EngineEvent::AddressChanged {
            view: first,
            url: "https://paid.test/editor".into(),
        });
        assert!(browser.lock().card.is_none());
        fake.take_calls();
        rpc(&browser, "select", json!({ "id": first.0 }));
        let card = browser.lock().card.as_ref().map(|(v, _)| *v);
        assert_eq!(card, Some(first));
        // Continue, and don't ask again: kept, so not even a new run asks.
        rpc(
            &browser,
            "nudge",
            json!({ "answer": "continue", "never": true }),
        );
        assert!(
            !fake
                .take_calls()
                .iter()
                .any(|c| matches!(c, Call::Navigate(..)))
        );
        let state = browser.lock();
        assert_eq!(state.nudges.json()["products"][0]["on"], false);
    }

    #[test]
    fn the_master_switch_and_a_product_switch_from_settings() {
        let (_fake, browser) = started();
        with_pack(&mut browser.lock());
        let set = |command: &str, body| browser.lock().settings_rpc(command, &body);
        assert_eq!(
            set("setNudge", json!({ "id": "editor", "on": false }))["ok"],
            true
        );
        assert_eq!(
            set("setNudge", json!({ "id": "nope", "on": false }))["error"],
            "no such product"
        );
        assert_eq!(
            set("setNudges", json!({ "on": "yes" }))["error"],
            "on must be true or false"
        );
        assert_eq!(set("setNudges", json!({ "on": false }))["ok"], true);
        let got = set("get", json!({}));
        assert_eq!(got["nudges"]["on"], false);
        assert_eq!(got["nudges"]["products"][0]["on"], false);
        set("setNudge", json!({ "id": "editor", "on": true }));
        // Switched off: nothing appears, whatever the product's own switch says.
        let view = browser.lock().active_view().unwrap();
        browser.event(EngineEvent::AddressChanged {
            view,
            url: "https://paid.test/editor".into(),
        });
        assert!(browser.lock().card.is_none());
    }
}
