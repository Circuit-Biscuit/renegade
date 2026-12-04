//! Layer 3's attribution (docs/specs/shield.md): when the page agent finds the script that keeps
//! putting back what a list's rule hid, Shield refuses that script on the site from the next
//! load, as an automatic recipe (origin `auto`, docs/specs/recipes.md) the user can switch off
//! or delete in Settings.
//!
//! Only where it is plain which script it was and that refusing it cannot take the site's own
//! code with it: one script in the call stack, from another site than the page's (and not one
//! the `shield-core` pack's `owners.json` names as the page site's own), at an address the
//! filter syntax can say exactly. A library between them (a framework's `append`) makes it
//! unclear, and then nothing is refused: the ledger names them. The verifier's trial of an
//! automatic recipe comes with the verifier.

use crate::{Error, site};
use url::Url;

/// The sites each owner serves its own pages' code and media from (`owners.json`): Reddit's
/// scripts come from `redditstatic.com`, its videos from `redd.it` (found on 2026-12-01: its
/// script bundle, refused as "another site's", took the video player with it).
pub type Owners = Vec<Vec<String>>;

/// The `shield-core` pack's `owners.json`, checked: groups of sites (registrable domains).
pub fn owners(text: &str) -> Result<Owners, Error> {
    let pack: serde_json::Value =
        serde_json::from_str(text).map_err(|_| Error::Pack("owners.json is not JSON"))?;
    let groups = pack["owners"].as_array().map_or(&[][..], Vec::as_slice);
    let plain = |s: &str| {
        (1..=100).contains(&s.len())
            && s.contains('.')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))
    };
    let owners: Option<Owners> = groups
        .iter()
        .map(|g| {
            let sites = g
                .as_array()?
                .iter()
                .map(|s| s.as_str().filter(|s| plain(s)));
            sites.map(|s| s.map(str::to_owned)).collect()
        })
        .collect();
    let owners = owners.ok_or(Error::Pack("owners.json: a site is not a domain"))?;
    match owners.len() <= 500 {
        true => Ok(owners),
        false => Err(Error::Pack("owners.json: too long")),
    }
}

/// Whether sites `a` and `b` are one owner's: the same site, or in one group of `owners`.
fn same_owner(owners: &Owners, a: &str, b: &str) -> bool {
    a == b
        || owners
            .iter()
            .any(|g| g.iter().any(|s| s == a) && g.iter().any(|s| s == b))
}

/// The rule that refuses the script that put an element back on a page at `page`, from the
/// scripts in the call stack: `||cdn.ads.example/tag.js^$script,domain=news.example`. `None`
/// when that is not plain, or the script is the site's own.
pub fn refusal(page: &str, scripts: &[String], owners: &Owners) -> Option<String> {
    let [script] = scripts else {
        return None;
    };
    let page_site = site(page)?;
    if same_owner(owners, &site(script)?, &page_site) {
        return None;
    }
    Some(format!("{}$script,domain={page_site}", address(script)?))
}

/// Whether `filter`, in the automatic recipe of `site`, is a [`refusal`] of the site's own
/// script, as `owners` says now: one learned before `owners.json` named that script's site,
/// taken out again.
pub fn refuses_own(site: &str, filter: &str, owners: &Owners) -> bool {
    let Some(rule) = filter.strip_prefix("||") else {
        return false;
    };
    if !rule.ends_with(&format!("$script,domain={site}")) {
        return false;
    }
    let host = rule.split(['/', '^', '$']).next().unwrap_or_default();
    crate::site(&format!("https://{host}/")).is_some_and(|s| same_owner(owners, &s, site))
}

/// The start of a filter rule that names `url` exactly, its query aside (`||host/path^`), if
/// the syntax can say it: a host and path of plain characters.
pub(crate) fn address(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    let path = url.path();
    let plain = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "./_-".contains(c))
    };
    if !(plain(host) && plain(path) && path.len() <= 512) {
        return None;
    }
    // `adblock` matches no `||host:port/` rule: past a port, `^*` stands for it.
    Some(match url.port() {
        Some(_) => format!("||{host}^*{path}^"),
        None => format!("||{host}{path}^"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://www.news.example/story";

    #[test]
    fn only_a_plain_lone_script_of_another_site_is_refused() {
        let one = |url: &str| refusal(PAGE, &[url.to_owned()], &Owners::new());
        assert_eq!(
            one("https://cdn.ads.example/tag/v2.js?x=1").as_deref(),
            Some("||cdn.ads.example/tag/v2.js^$script,domain=news.example")
        );
        // The site's own, a library in between, an address the syntax cannot say exactly.
        assert_eq!(one("https://static.news.example/app.js"), None);
        let two = [
            "https://code.jquery.example/jquery.js".to_owned(),
            "https://cdn.ads.example/tag.js".to_owned(),
        ];
        assert_eq!(refusal(PAGE, &two, &Owners::new()), None);
        assert_eq!(refusal(PAGE, &[], &Owners::new()), None);
        assert_eq!(one("https://cdn.ads.example/a^b$c.js"), None);
        assert_eq!(one("not a url"), None);
        // As adblock matches them: the script, on the site, and not another one.
        for script in [
            "https://cdn.ads.example/tag/v2.js",
            "http://cdn.ads.example:8080/tag/v2.js",
        ] {
            let rule = one(script).unwrap();
            let mut set = adblock::lists::FilterSet::new(false);
            set.add_filter_list(rule, Default::default());
            let engine = adblock::Engine::new_with_filter_set(set);
            let blocks = |url: &str, page: &str| {
                let request = adblock::request::Request::new(url, page, "script", "GET").unwrap();
                engine.check_network_request(&request).should_block()
            };
            assert!(blocks(&format!("{script}?cache=1"), PAGE));
            assert!(!blocks(script, "https://other.example/"));
            assert!(!blocks(&script.replace("v2.js", "v3.js"), PAGE));
        }
        assert_eq!(
            one("http://cdn.ads.example:8080/tag.js").as_deref(),
            Some("||cdn.ads.example^*/tag.js^$script,domain=news.example")
        );
    }

    #[test]
    fn a_script_the_owners_name_as_the_sites_own_is_not_refused() {
        let owners = owners(include_str!("../../../packs/shield-core/owners.json")).unwrap();
        let post = "https://www.reddit.com/r/factorio/comments/1y510u9/a_video/";
        let bundle = ["https://www.redditstatic.com/js/concat".to_owned()];
        assert_eq!(refusal(post, &bundle, &owners), None);
        let ad = ["https://cdn.ads.example/tag.js".to_owned()];
        assert_eq!(
            refusal(post, &ad, &owners).as_deref(),
            Some("||cdn.ads.example/tag.js^$script,domain=reddit.com")
        );
        // The rule an earlier version learned on the owner's profile, taken out; others kept.
        let learned = "||www.redditstatic.com/js/concat^$script,domain=reddit.com";
        assert!(refuses_own("reddit.com", learned, &owners));
        assert!(!refuses_own(
            "reddit.com",
            "||cdn.ads.example/tag.js^$script,domain=reddit.com",
            &owners
        ));
        assert!(!refuses_own(
            "reddit.com",
            "||ads.reddit.com/x^$image,domain=reddit.com",
            &owners
        ));
        assert!(!refuses_own("other.example", learned, &owners));
        // An ad network is never anyone's own.
        assert!(
            owners
                .iter()
                .flatten()
                .all(|s| !s.contains("doubleclick") && !s.contains("googlesyndication"))
        );
        // Checked: not a domain, not a list.
        assert!(super::owners(r#"{"owners": [["reddit.com", "a b"]]}"#).is_err());
        assert!(super::owners(r#"{"owners": ["reddit.com"]}"#).is_err());
    }
}
