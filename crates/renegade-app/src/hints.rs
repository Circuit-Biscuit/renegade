//! Hints (D106): one line in the Shield pane at a moment the AI would have helped and is off
//! (ai.md, The exit). Rare: each hint at most once a run, never in a burner's tab, never again
//! once the user says "Don't show again" (kept in `ai.config`).
//!
//! With AI on, the same moments are Forge's offer instead (shield.md, layer 4; D107): "Ads got
//! through. Let the AI study this site?", each time, since the AI can act on it. Where the page
//! can be rebuilt (AI on, or the site has an extractor), the verifier's moment is Reforge's offer
//! too (layer 5, D109): "Rebuild it without the ads?", each time.

use std::collections::BTreeSet;

use renegade_engine::ViewId;
use serde_json::{Value, json};

/// The hints: an id (what `ai.config` keeps), the line with AI off, the offer with AI on, and
/// the offer when the page can be rebuilt (none for a moment Reforge does not answer).
pub const HINTS: &[(&str, &str, &str, Option<&str>)] = &[
    // The user reported that an ad got through.
    (
        "ads",
        "Ads got through here. AI could write a fix.",
        "Ads got through. Let the AI study this site?",
        None,
    ),
    // The verifier's loop guard gave up on the page.
    (
        "clean",
        "This page can't be fully cleaned. AI could fix it.",
        "This page can't be fully cleaned. Let the AI study this site?",
        Some("This page can't be fully cleaned. Rebuild it without the ads?"),
    ),
];

/// The hints of this run.
#[derive(Default)]
pub struct Hints {
    /// Those shown this run.
    shown: BTreeSet<&'static str>,
    /// The one showing: the tab, its page, the hint's id, and whether it is Forge's offer and
    /// Reforge's.
    showing: Option<(ViewId, String, &'static str, bool, bool)>,
}

impl Hints {
    /// Moment `id` happened on tab `view` at `url`. `forge`: Forge can run there (AI on, not a
    /// burner's tab): its offer shows. `rebuild`: Reforge can rebuild the page there: its offer
    /// shows, if the moment has one. Else `wanted`: AI is off, the user has not said "Don't show
    /// again", and the tab is not a burner's: the hint shows, unless it did this run.
    pub fn offer(
        &mut self,
        id: &'static str,
        view: ViewId,
        url: &str,
        forge: bool,
        rebuild: bool,
        wanted: bool,
    ) {
        let rebuild = rebuild && HINTS.iter().any(|h| h.0 == id && h.3.is_some());
        if forge || rebuild || (wanted && self.shown.insert(id)) {
            self.showing = Some((view, url.to_owned(), id, forge, rebuild));
        }
    }

    /// The hint for the shell, while its tab shows the page it came on.
    pub fn shell(&self, view: Option<ViewId>, url: &str) -> Option<Value> {
        let (on, page, id, forge, rebuild) = self.showing.as_ref()?;
        let (_, hint, offer, rebuilt) = HINTS.iter().find(|(h, ..)| h == id)?;
        let text = match (rebuilt.filter(|_| *rebuild), forge) {
            (Some(text), _) => text,
            (None, true) => offer,
            (None, false) => hint,
        };
        (Some(*on) == view && page == url)
            .then(|| json!({ "id": id, "text": text, "forge": forge, "rebuild": rebuild }))
    }

    /// The user answered the showing hint or offer: it goes. Its id, for "Don't show again".
    pub fn answered(&mut self) -> Option<&'static str> {
        self.showing.take().map(|(_, _, id, ..)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_shows_once_a_run_on_its_page_and_only_when_wanted() {
        let (a, b) = (ViewId(1), ViewId(2));
        let mut hints = Hints::default();
        hints.offer("ads", a, "https://x.example/", false, false, false);
        assert_eq!(hints.shell(Some(a), "https://x.example/"), None);
        hints.offer("ads", a, "https://x.example/", false, false, true);
        let shown = hints.shell(Some(a), "https://x.example/").unwrap();
        assert_eq!(
            (&shown["id"], &shown["forge"]),
            (&json!("ads"), &json!(false))
        );
        // Only on its tab and page.
        assert_eq!(hints.shell(Some(b), "https://x.example/"), None);
        assert_eq!(hints.shell(Some(a), "https://x.example/next"), None);
        // Answered: gone, and not shown again this run.
        assert_eq!(hints.answered(), Some("ads"));
        hints.offer("ads", b, "https://y.example/", false, false, true);
        assert_eq!(hints.shell(Some(b), "https://y.example/"), None);
        // Another hint still may.
        hints.offer("clean", b, "https://y.example/", false, false, true);
        assert_eq!(
            hints.shell(Some(b), "https://y.example/").unwrap()["id"],
            "clean"
        );
        // With AI on, Forge's offer: each time, whatever was shown.
        hints.answered();
        for _ in 0..2 {
            hints.offer("ads", a, "https://x.example/", true, false, false);
            let offer = hints.shell(Some(a), "https://x.example/").unwrap();
            assert_eq!(offer["forge"], true);
            assert_eq!(
                offer["text"],
                "Ads got through. Let the AI study this site?"
            );
            hints.answered();
        }
    }

    #[test]
    fn a_page_that_cannot_be_cleaned_offers_its_rebuild_each_time() {
        let a = ViewId(1);
        let mut hints = Hints::default();
        // AI off, the site's extractor takes the page: Reforge's offer alone, each time, even
        // after "Don't show again" and the hint shown this run.
        for wanted in [true, false, false] {
            hints.offer("clean", a, "https://x.example/", false, true, wanted);
            let offer = hints.shell(Some(a), "https://x.example/").unwrap();
            assert_eq!(
                (&offer["forge"], &offer["rebuild"], &offer["text"]),
                (
                    &json!(false),
                    &json!(true),
                    &json!("This page can't be fully cleaned. Rebuild it without the ads?")
                )
            );
            hints.answered();
        }
        // AI on: both offers on the one line.
        hints.offer("clean", a, "https://x.example/", true, true, false);
        let offer = hints.shell(Some(a), "https://x.example/").unwrap();
        assert_eq!(
            (&offer["forge"], &offer["rebuild"]),
            (&json!(true), &json!(true))
        );
        hints.answered();
        // An ad reported is Forge's to answer, not Reforge's.
        hints.offer("ads", a, "https://x.example/", false, true, false);
        assert_eq!(hints.shell(Some(a), "https://x.example/"), None);
    }
}
