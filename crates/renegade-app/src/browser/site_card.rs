//! The site card (docs/specs/experience.md, "The site card"): the shell's one card for the
//! showing page's site. Its persona, Shield and Data sections use the state the shell already
//! has and the RPCs of the persona switcher, the Shield panel and Scrub; this module adds what
//! only the card shows: the site's fixes and saved logins, and switching a fix from the card.

use super::State;
use renegade_engine::Engine;
use serde_json::{Value, json};

impl<E: Engine> State<E> {
    /// The card's own RPCs, or `None` for a command that is not one of them.
    pub(super) fn site_card_rpc(&mut self, command: &str, body: &Value) -> Option<Value> {
        match command {
            // The showing page's site: its fixes (recipes in use) and the usernames saved for it.
            "siteCard" => {
                let site = self
                    .tabs
                    .get(self.active)
                    .and_then(|t| renegade_shield::site(&t.url));
                let Some(site) = site else {
                    return Some(json!({ "error": "not a web page" }));
                };
                let fixes: Vec<Value> = match self.recipes.json() {
                    Value::Array(all) => all.into_iter().filter(|r| r["site"] == site).collect(),
                    _ => Vec::new(),
                };
                let logins = self.logins.usernames(&site);
                Some(json!({ "site": site, "fixes": fixes, "logins": logins }))
            }
            // A fix switched or rolled back from the card: as Settings › Shield does it.
            "setRecipe" | "rollBackRecipe" => Some(self.settings_rpc(command, body)),
            _ => None,
        }
    }
}
