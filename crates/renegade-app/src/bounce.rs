//! Bounce tracking (docs/specs/personas.md, "Bounce tracking"; D34, D49): a site a tab passes
//! through on its way somewhere else, which the user never used, gets its cookies and storage
//! in that persona cleared once a grace period has passed, unless the user uses it meanwhile.
//!
//! - **Passed through**: a step of a server's redirect, or a page left for another address
//!   within [`QUICK_MS`] of its start, with no click or key from the user on it and not by a
//!   click of theirs; and neither the site the chain of such steps started from nor the one it
//!   went on to.
//! - **Used**: a click or a key on one of its pages, in the top frame (the page agent says so).
//!   A site used within [`USED_MS`], one the persona is signed in to (its account is known), or
//!   one in truth mode, is never cleared; nor is a sign-in provider (the identity pack's
//!   `signin.json`), which a silent single sign-on passes through when the user is already
//!   signed in there: clearing it would sign the user out everywhere it signs them in.
//! - **Grace**: [`GRACE_MS`], counted from the last time it was passed through. Checked as a tab
//!   of the persona starts a navigation, through that tab's DevTools session (Scrub's commands).

use renegade_store::Bounce;

/// How soon a page left for another address counts as passed through, unused.
pub const QUICK_MS: i64 = 10_000;
/// How long a site passed through keeps its data first.
pub const GRACE_MS: i64 = 60 * 60 * 1000;
/// How long the user's use of a site keeps it from being cleared.
pub const USED_MS: i64 = 45 * 24 * 60 * 60 * 1000;

/// One tab's way through sites: where the current chain of quick steps started, and the step
/// it is on.
#[derive(Debug, Default)]
pub struct Chain {
    /// The site the user was on before the chain's first quick step.
    from: Option<String>,
    /// The site and origin of the current step, when it started, and whether the user touched it.
    at: Option<(String, String, i64, bool)>,
    /// The next step is one the user asked the browser for: the address bar, back or forward.
    user: bool,
}

impl Chain {
    /// The tab goes to `url` (`site` and `origin`) at `now`: a server's redirect step
    /// (`redirect`), or a navigation the user's click started (`gesture`). Returns the site and
    /// origin it passed through, if the step it leaves was one.
    pub fn browse(
        &mut self,
        site: Option<String>,
        origin: String,
        redirect: bool,
        gesture: bool,
        now: i64,
    ) -> Option<(String, String)> {
        let gesture = gesture || std::mem::take(&mut self.user);
        let next = site.map(|site| (site, origin, now, false));
        let (left, left_origin, started, touched) = std::mem::replace(&mut self.at, next)?;
        let quick = redirect || (!gesture && !touched && now - started < QUICK_MS);
        if !quick {
            self.from = Some(left);
            return None;
        }
        let to = self.at.as_ref().map(|(site, ..)| site);
        let through = to.is_some_and(|to| *to != left) && self.from.as_ref() != Some(&left);
        through.then_some((left, left_origin))
    }

    /// The next step is the user's, through the browser itself (no click in the page).
    pub fn user(&mut self) {
        self.user = true;
    }

    /// The user clicked or typed on the current page.
    pub fn touched(&mut self) {
        if let Some((.., touched)) = &mut self.at {
            *touched = true;
        }
    }
}

/// Whether `site` (a registrable domain) is a sign-in provider: the identity pack's
/// `signin.json`. Never cleared as a bounce.
pub fn signin_provider(site: &str) -> bool {
    static PROVIDERS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    // ponytail: the identity pack's seed copy, like its other files.
    let providers =
        PROVIDERS.get_or_init(|| providers(include_str!("../../../packs/identity/signin.json")));
    providers.iter().any(|p| p == site)
}

/// The providers a `signin.json` lists; none if it is not one.
fn providers(json: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let listed = value["providers"].as_array().map_or(&[][..], Vec::as_slice);
    listed
        .iter()
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect()
}

/// Whether a site passed through at `now`, with record `row`, is to be cleared later: not one
/// the user used within [`USED_MS`].
pub fn counts(row: &Bounce, now: i64) -> bool {
    row.touched == 0 || now - row.touched > USED_MS
}

/// Whether a record is due for clearing at `now`: passed through more than [`GRACE_MS`] ago, and
/// not used since.
pub fn due(row: &Bounce, now: i64) -> bool {
    row.bounced > 0 && now - row.bounced >= GRACE_MS && row.touched < row.bounced
}

/// The ledger line for the page a tab landed on.
pub fn ledger(site: &str) -> String {
    format!(
        "bounce tracking: passed through {site}, which you never used: its cookies and storage in this persona are cleared in an hour unless you use it"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(
        chain: &mut Chain,
        site: &str,
        redirect: bool,
        gesture: bool,
        now: i64,
    ) -> Option<String> {
        let origin = format!("https://{site}");
        chain
            .browse(Some(site.into()), origin, redirect, gesture, now)
            .map(|(site, _)| site)
    }

    #[test]
    fn a_site_passed_through_quickly_and_unused_is_a_bounce_and_others_are_not() {
        let mut chain = Chain::default();
        assert_eq!(
            go(&mut chain, "news.example", false, false, 0),
            None,
            "the first page"
        );
        // A click on a link: through a server redirect and a page that leaves at once.
        assert_eq!(
            go(&mut chain, "t.example", false, true, 60_000),
            None,
            "the user stayed a minute"
        );
        assert_eq!(
            go(&mut chain, "r.example", true, false, 60_100),
            Some("t.example".into())
        );
        assert_eq!(
            go(&mut chain, "shop.example", false, false, 61_000),
            Some("r.example".into())
        );
        // The landing page, used: leaving it is no bounce, even quickly.
        chain.touched();
        assert_eq!(go(&mut chain, "other.example", false, false, 62_000), None);
        // A page left quickly by the user's click is no bounce.
        assert_eq!(go(&mut chain, "fast.example", false, true, 63_000), None);
        // Through a sign-in that sends the tab back: the sign-in passed through, the site it
        // started from did not.
        let mut chain = Chain::default();
        go(&mut chain, "a.example", false, false, 0);
        assert_eq!(go(&mut chain, "sso.example", false, true, 60_000), None);
        assert_eq!(
            go(&mut chain, "a.example", true, false, 60_100),
            Some("sso.example".into())
        );
        assert_eq!(go(&mut chain, "a.example", true, false, 60_200), None);
        // A step within one site is no bounce.
        let mut chain = Chain::default();
        go(&mut chain, "a.example", false, false, 0);
        assert_eq!(go(&mut chain, "a.example", true, false, 100), None);
        // A page left from the address bar, quickly, is no bounce.
        let mut chain = Chain::default();
        go(&mut chain, "a.example", false, false, 0);
        go(&mut chain, "b.example", false, true, 60_000);
        chain.user();
        assert_eq!(go(&mut chain, "c.example", false, false, 61_000), None);
        assert_eq!(
            go(&mut chain, "d.example", false, false, 62_000),
            Some("c.example".into()),
            "once"
        );
        // A page that is no web site has none to clear.
        let mut chain = Chain::default();
        go(&mut chain, "a.example", false, false, 0);
        assert_eq!(chain.browse(None, String::new(), false, false, 5_000), None);
        assert_eq!(go(&mut chain, "b.example", false, false, 6_000), None);
    }

    #[test]
    fn sign_in_providers_are_listed_by_their_sites_and_never_cleared() {
        let listed = providers(include_str!("../../../packs/identity/signin.json"));
        assert!(listed.len() >= 10, "{listed:?}");
        for provider in &listed {
            // Each is a registrable domain, as bounce tracking keys sites.
            assert_eq!(
                renegade_shield::site(&format!("https://login.{provider}/")).as_deref(),
                Some(provider.as_str())
            );
        }
        for site in [
            "google.com",
            "microsoftonline.com",
            "apple.com",
            "github.com",
            "okta.com",
            "auth0.com",
        ] {
            assert!(signin_provider(site), "{site}");
        }
        assert!(!signin_provider("tracker.example"));
        assert!(!signin_provider("accounts.google.com"), "sites, not hosts");
        assert!(providers("not json").is_empty());
    }

    #[test]
    fn a_bounce_is_cleared_after_the_grace_period_unless_the_site_was_used() {
        let row = |touched, bounced| Bounce {
            touched,
            bounced,
            ..Bounce::default()
        };
        let now = 100 * USED_MS;
        assert!(counts(&row(0, 0), now));
        assert!(!counts(&row(now - 1000, 0), now), "used lately");
        assert!(counts(&row(now - USED_MS - 1, 0), now), "used long ago");
        assert!(
            !due(&row(0, now - GRACE_MS + 1), now),
            "in its grace period"
        );
        assert!(due(&row(0, now - GRACE_MS), now));
        assert!(!due(&row(now - 10, now - GRACE_MS), now), "used since");
        assert!(!due(&row(0, 0), now), "never passed through");
    }
}
