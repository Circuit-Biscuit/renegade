//! The shell's popups (D146, docs/specs/experience.md, "Popups"): the Shield panel, the report
//! form, the persona switcher, the site card and Scrub's options, each in a small window under the
//! button that opens it. The page covers everything under the top bar (D16), so they are a panel
//! window over the tabs (`Engine::create_panel`) showing `renegade://shell/panel.html`, one a
//! window and one pane at a time. The panel's page has the keyboard while it shows; Esc, a click
//! anywhere else, or its button again closes it.

use super::State;
use renegade_engine::{Engine, Rect, ViewId};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// The panel's page, from the shell.
pub const PANEL_URL: &str = "renegade://shell/panel.html";

/// The panes the panel shows, by the names the shell and the page use.
const PANES: [&str; 5] = ["shield", "report", "persona", "site", "scrub"];

/// A click on a pane's button closes the panel twice: the click takes the keyboard from it first
/// (its page's `blur`), then the button asks for it. A button asked for this soon after its pane
/// closed that way leaves it closed.
const TOGGLE: Duration = Duration::from_millis(400);

/// Gap between the button and the panel, and the least room kept to the window's edges, in DIP.
const GAP: i32 = 4;
const MARGIN: i32 = 8;
/// How far under the top of the page a centred card sits, in DIP.
const CARD_TOP: i32 = 48;

#[derive(Default)]
pub struct Panel {
    /// The panel's window, made the first time a pane opens.
    pub view: Option<ViewId>,
    /// Its page has loaded and asked for its pane.
    ready: bool,
    /// The pane showing, or none: the window is hidden.
    pane: Option<&'static str>,
    /// The button it hangs from, in the shell's DIP.
    anchor: Rect,
    /// The page's size as it last said, in DIP: the window shows once it has said one.
    size: Option<(i32, i32)>,
    /// The keyboard was in the shell when the pane opened: it goes back to its button.
    from_keyboard: bool,
    /// The pane that last closed because something else was clicked, and when.
    blurred: Option<(&'static str, Instant)>,
    /// Centred on `anchor`'s left edge rather than hanging from it: the nudge card (D152).
    centred: bool,
}

impl Panel {
    /// The pane showing, if any.
    pub fn pane(&self) -> Option<&'static str> {
        self.pane
    }

    /// Opens `pane` under `anchor`, or switches to it in place (`anchor` none: from the panel
    /// itself, the site card's Details). Its own button again closes it, as does the click that
    /// just closed it. Returns whether a pane shows now.
    fn open(&mut self, pane: &str, anchor: Option<Rect>, keyboard: bool, now: Instant) -> bool {
        let Some(pane) = PANES.iter().copied().find(|&p| p == pane) else {
            return self.pane.is_some();
        };
        let by_button = anchor.is_some();
        let just_closed = self
            .blurred
            .is_some_and(|(p, at)| p == pane && now.duration_since(at) < TOGGLE);
        if by_button && (self.pane == Some(pane) || just_closed) {
            self.pane = None;
            return false;
        }
        if let Some(anchor) = anchor {
            self.anchor = anchor;
            self.centred = false;
            self.from_keyboard = keyboard;
            // A new place: shown once the page has measured the pane (it does for every pane).
            self.size = None;
        }
        if anchor.is_none() && self.pane.is_none() {
            return false;
        }
        self.pane = Some(pane);
        true
    }

    /// Opens `pane` near the top of `page`, centred, at the app's own wish (the nudge card,
    /// D152): no button toggles it, and the keyboard goes to the page when it closes.
    pub(super) fn open_centred(&mut self, pane: &'static str, page: Rect) {
        self.pane = Some(pane);
        self.centred = true;
        self.from_keyboard = false;
        self.size = None;
        self.anchor = Rect {
            x: page.x + page.width / 2,
            y: page.y + CARD_TOP - GAP,
            width: 0,
            height: 0,
        };
    }

    /// Closes the pane; `blurred` when something else was clicked.
    pub(super) fn close(&mut self, blurred: bool, now: Instant) {
        if let (true, Some(pane)) = (blurred, self.pane) {
            self.blurred = Some((pane, now));
        }
        self.pane = None;
    }

    /// Where the window goes in a shell of `width`×`height` DIP: under its button, from its left
    /// edge, moved left as far as it must to stay in the window, and no taller than the room below
    /// (the page scrolls inside).
    fn rect(&self, width: i32, height: i32) -> Option<Rect> {
        let (w, h) = self.size?;
        let w = w.min(width - 2 * MARGIN).max(1);
        let x = if self.centred {
            self.anchor.x - w / 2
        } else {
            self.anchor.x
        };
        let x = x.min(width - MARGIN - w).max(MARGIN);
        let y = self.anchor.y + self.anchor.height + GAP;
        let h = h.min(height - MARGIN - y).max(1);
        Some(Rect {
            x,
            y,
            width: w,
            height: h,
        })
    }
}

/// A rectangle in a body, `{x, y, width, height}`; none if a field is missing.
fn rect_of(body: &Value) -> Option<Rect> {
    let field = |name: &str| {
        let v = body[name].as_f64()?;
        Some(v.round().clamp(0.0, 100_000.0) as i32)
    };
    Some(Rect {
        x: field("x")?,
        y: field("y")?,
        width: field("width")?,
        height: field("height")?,
    })
}

impl<E: Engine> State<E> {
    /// The panel's RPCs, from the shell's buttons and from the panel's own page, or `None` for a
    /// command that is not one of them.
    pub(super) fn panel_rpc(&mut self, command: &str, body: &Value) -> Option<Value> {
        match command {
            // A button: `pane`, its rectangle as `anchor`, and whether the keyboard pressed it.
            // From the panel: `pane` alone, shown in its place.
            "panel" => {
                let pane = body["pane"].as_str().unwrap_or_default();
                let anchor = rect_of(&body["anchor"]);
                let keyboard = body["keyboard"].as_bool().unwrap_or(false);
                match self.panel.open(pane, anchor, keyboard, Instant::now()) {
                    true => self.show_pane(),
                    false => self.hide_panel(false),
                }
            }
            "panelReady" => {
                self.panel.ready = true;
                let mut state = self.state_json();
                state["pane"] = json!(self.panel.pane);
                state["nudge"] = self.card_json();
                return Some(state);
            }
            // The page measured its pane: the window takes that size, and shows.
            "panelSize" => {
                let (w, h) = (body["width"].as_f64(), body["height"].as_f64());
                if let (Some(w), Some(h)) = (w, h) {
                    let dip = |v: f64| v.ceil().clamp(1.0, 10_000.0) as i32;
                    self.panel.size = Some((dip(w), dip(h)));
                    self.place_panel();
                }
            }
            // Esc, Close or an action that is done (`blurred`: something else was clicked, and has
            // the keyboard).
            "closePanel" => {
                let blurred = body["blurred"].as_bool().unwrap_or(false);
                if self.panel.pane.is_some() {
                    self.panel.close(blurred, Instant::now());
                    self.hide_panel(!blurred);
                }
            }
            _ => return None,
        }
        Some(json!({ "ok": true, "pane": self.panel.pane }))
    }

    /// The panel shows its pane: made the first time, told which pane once its page is there,
    /// and placed once the page has measured it.
    pub(super) fn show_pane(&mut self) {
        let Some(shell) = self.shell else { return };
        let view = *self
            .panel
            .view
            .get_or_insert_with(|| self.engine.create_panel(shell, PANEL_URL));
        if self.panel.ready {
            let (pane, nudge) = (self.panel.pane, self.card_json());
            let event = json!({ "type": "pane", "pane": pane, "nudge": nudge });
            self.engine
                .run_script(view, &format!("renegade.dispatch({event})"));
        }
        self.place_panel();
    }

    fn place_panel(&mut self) {
        let (Some(view), Some(_)) = (self.panel.view, self.panel.pane) else {
            return;
        };
        // The shell's size: the page's area ends at its right and bottom edges.
        let (width, height) = (
            self.content.x + self.content.width,
            self.content.y + self.content.height,
        );
        if let Some(rect) = self.panel.rect(width, height) {
            self.engine.set_bounds(view, rect);
            self.engine.set_visible(view, true);
        }
    }

    /// Hides the panel; `refocus`: the keyboard goes back to the pane's button if it opened the
    /// pane, else to the page. A click elsewhere already put it where it belongs.
    pub(super) fn hide_panel(&mut self, refocus: bool) {
        if let Some(view) = self.panel.view {
            self.engine.set_visible(view, false);
        }
        if !refocus {
            return;
        }
        match (self.panel.from_keyboard, self.shell, self.active_view()) {
            (true, Some(shell), _) => {
                self.engine.focus(shell);
                self.dispatch(json!({ "type": "panelClosed" }));
            }
            (false, _, Some(page)) => self.engine.focus(page),
            _ => {}
        }
    }

    /// What the nudge card says, if one is up.
    fn card_json(&self) -> Value {
        self.card
            .as_ref()
            .map_or(Value::Null, |(_, card)| card.json())
    }

    /// Hands an event to the panel's page, as to the shell's.
    pub(super) fn dispatch_panel(&self, event: &Value) {
        if let (true, Some(view)) = (self.panel.ready, self.panel.view) {
            self.engine
                .run_script(view, &format!("renegade.dispatch({event})"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUTTON: Rect = Rect {
        x: 600,
        y: 8,
        width: 30,
        height: 28,
    };

    #[test]
    fn a_button_opens_its_pane_and_closes_it_again() {
        let (mut panel, now) = (Panel::default(), Instant::now());
        assert!(panel.open("shield", Some(BUTTON), false, now));
        assert_eq!(panel.pane(), Some("shield"));
        assert!(!panel.open("shield", Some(BUTTON), false, now));
        assert_eq!(panel.pane(), None);
        // Not a pane: nothing changes.
        assert!(!panel.open("nonsense", Some(BUTTON), false, now));
    }

    #[test]
    fn one_pane_at_a_time() {
        let (mut panel, now) = (Panel::default(), Instant::now());
        panel.open("shield", Some(BUTTON), false, now);
        assert!(panel.open("persona", Some(BUTTON), false, now));
        assert_eq!(panel.pane(), Some("persona"));
        // From the panel itself (the site card's Details): the same window, another pane.
        assert!(panel.open("report", None, false, now));
        assert_eq!(panel.pane(), Some("report"));
        // But never from nothing: a closed panel opens only from its button.
        panel.close(false, now);
        assert!(!panel.open("report", None, false, now));
    }

    #[test]
    fn the_click_that_closed_a_pane_on_its_button_leaves_it_closed() {
        let (mut panel, now) = (Panel::default(), Instant::now());
        panel.open("shield", Some(BUTTON), false, now);
        panel.close(true, now);
        let soon = now + Duration::from_millis(100);
        assert!(!panel.open("shield", Some(BUTTON), false, soon));
        // Another button opens its own pane at once; this one does, a moment later.
        assert!(panel.open("persona", Some(BUTTON), false, soon));
        panel.close(false, soon);
        assert!(panel.open("shield", Some(BUTTON), false, now + TOGGLE));
    }

    #[test]
    fn the_panel_hangs_under_its_button_inside_the_window() {
        let mut panel = Panel::default();
        panel.open("shield", Some(BUTTON), false, Instant::now());
        // Not measured yet: not placed.
        assert_eq!(panel.rect(1000, 700), None);
        panel.size = Some((320, 200));
        let r = panel.rect(1000, 700).unwrap();
        assert_eq!((r.x, r.y, r.width, r.height), (600, 40, 320, 200));
        // Near the right edge: moved left to fit.
        panel.anchor.x = 900;
        assert_eq!(panel.rect(1000, 700).unwrap().x, 1000 - MARGIN - 320);
        // Taller than the room below: cut to it (the page scrolls).
        panel.size = Some((320, 900));
        assert_eq!(panel.rect(1000, 700).unwrap().height, 700 - MARGIN - 40);
        // A window narrower than the panel: as wide as it can be, from its margin.
        let r = panel.rect(200, 700).unwrap();
        assert_eq!((r.x, r.width), (MARGIN, 200 - 2 * MARGIN));
    }

    #[test]
    fn a_pane_is_made_shown_once_measured_and_hidden_again() {
        use crate::browser::tests::{SHELL, rpc, started};
        use renegade_engine::Call;
        let (fake, browser) = started();
        let layout = json!({ "x": 240, "y": 44, "width": 760, "height": 656 });
        rpc(&browser, "layout", layout);
        fake.take_calls();
        let anchor = json!({ "x": 600, "y": 8, "width": 30, "height": 28 });
        rpc(
            &browser,
            "panel",
            json!({ "pane": "shield", "anchor": anchor }),
        );
        let calls = fake.take_calls();
        let Some(Call::CreatePanel { window, view, url }) = calls.first().cloned() else {
            panic!("no panel: {calls:?}");
        };
        assert_eq!((window, url.as_str()), (SHELL, PANEL_URL));
        // Not shown before its page has measured the pane.
        assert!(!calls.contains(&Call::SetVisible(view, true)));
        rpc(&browser, "panelReady", json!({}));
        rpc(
            &browser,
            "panelSize",
            json!({ "width": 320, "height": 200 }),
        );
        let rect = Rect {
            x: 600,
            y: 40,
            width: 320,
            height: 200,
        };
        let calls = fake.take_calls();
        assert!(calls.contains(&Call::SetBounds(view, rect)));
        assert!(calls.contains(&Call::SetVisible(view, true)));
        // Esc: hidden, and the keyboard goes back to the page (a click opened it).
        rpc(&browser, "closePanel", json!({}));
        let calls = fake.take_calls();
        assert!(calls.contains(&Call::SetVisible(view, false)));
        assert!(matches!(calls.last(), Some(Call::Focus(v)) if *v != SHELL));
    }

    #[test]
    fn a_centred_card_sits_over_the_middle_of_the_page() {
        let mut panel = Panel::default();
        let page = Rect {
            x: 240,
            y: 44,
            width: 760,
            height: 656,
        };
        panel.open_centred("nudge", page);
        panel.size = Some((440, 200));
        let r = panel.rect(1000, 700).unwrap();
        assert_eq!((r.x, r.y), (240 + 380 - 220, 44 + CARD_TOP));
        // A button opens its pane under it again, not centred.
        panel.open("shield", Some(BUTTON), false, Instant::now());
        panel.size = Some((320, 200));
        assert_eq!(panel.rect(1000, 700).unwrap().x, 600);
    }

    #[test]
    fn a_rectangle_needs_every_field() {
        let r = rect_of(&json!({ "x": 1.4, "y": 2, "width": 3, "height": 4 })).unwrap();
        assert_eq!((r.x, r.y, r.width, r.height), (1, 2, 3, 4));
        assert!(rect_of(&json!({ "x": 1, "y": 2 })).is_none());
        assert!(rect_of(&Value::Null).is_none());
    }
}
