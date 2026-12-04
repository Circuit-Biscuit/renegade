//! Nudges (docs/specs/nudges.md, D152): on the site of a paid product the `nudges` pack names, a
//! card over the page says a free alternative exists. Once per product a run, never again for a
//! product the user silenced, and never with the master switch off. Which sites and which
//! alternatives is the pack's (AGENTS.md rule 4); this is the mechanism.

use anyhow::{Result, bail};
use renegade_store::Setting;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The master switch, Settings › Nudges. On unless switched off.
pub const ON: Setting<bool> = Setting::new("nudges.on");
/// The products the user said "Don't ask again" for: their ids, one a line.
pub const SILENCED: Setting<String> = Setting::new("nudges.silenced");

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub name: String,
    pub url: String,
}

/// One entry of the pack: a paid product, where its site is, and the free alternative.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nudge {
    pub id: String,
    pub product: String,
    /// Hosts without `www.`; a subdomain counts with its host.
    pub hosts: Vec<String>,
    /// Paths on those hosts, `*` matching any run of characters; none: the whole host.
    #[serde(default)]
    pub paths: Vec<String>,
    pub alternative: Alternative,
    /// The card's body instead of the usual one.
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Deserialize)]
struct Pack {
    nudges: Vec<Nudge>,
}

/// The pack's `nudges.json`, read and checked. Signed or not, it is checked as input: an entry
/// that could send a tab somewhere odd, or match everything, fails the pack (and it is rolled
/// back, packs.rs).
pub fn from_pack(text: &str) -> Result<Vec<Nudge>> {
    let pack: Pack = serde_json::from_str(text)?;
    let mut ids = BTreeSet::new();
    for n in &pack.nudges {
        let id_ok = !n.id.is_empty()
            && n.id.len() <= 40
            && n.id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !id_ok || !ids.insert(n.id.as_str()) {
            bail!(
                "nudge id {:?} is not a short lowercase name of its own",
                n.id
            );
        }
        let short = |s: &str, max: usize| !s.trim().is_empty() && s.chars().count() <= max;
        if !short(&n.product, 60) || !short(&n.alternative.name, 40) {
            bail!("{}: product and alternative need short names", n.id);
        }
        if n.message.as_deref().is_some_and(|m| !short(m, 300)) {
            bail!(
                "{}: the message is empty or longer than 300 characters",
                n.id
            );
        }
        let host_ok = |h: &String| {
            h.contains('.')
                && !h.starts_with("www.")
                && h.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.".contains(&b))
        };
        if n.hosts.is_empty() || !n.hosts.iter().all(host_ok) {
            bail!("{}: hosts must be bare lowercase domains", n.id);
        }
        if !n.paths.iter().all(|p| p.starts_with('/') && p.len() > 1) {
            bail!("{}: a path starts with / and is not the root", n.id);
        }
        let url = &n.alternative.url;
        if !url.starts_with("https://") || renegade_shield::host(url).is_none() {
            bail!("{}: the alternative's address must be https", n.id);
        }
    }
    Ok(pack.nudges)
}

/// Whether `path` fits `pattern`, where `*` stands for any run of characters.
fn glob(pattern: &str, path: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = path.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// The host (without `www.`) and path of an http(s) URL.
fn host_and_path(url: &str) -> Option<(String, &str)> {
    let host = renegade_shield::host(url)?;
    let host = host.strip_prefix("www.").map(str::to_owned).unwrap_or(host);
    let after = url.split_once("://")?.1;
    let path = after.find('/').map_or("/", |at| &after[at..]);
    let path = path.split(['?', '#']).next().unwrap_or("/");
    Some((host, path))
}

/// What the card says, for the panel's page.
#[derive(Clone, Debug)]
pub struct Card {
    pub nudge: Nudge,
    /// The site the user was going to, for "Continue to …".
    pub host: String,
}

impl Card {
    pub fn json(&self) -> Value {
        let n = &self.nudge;
        json!({
            "id": n.id,
            "product": n.product,
            "alternative": n.alternative.name,
            "url": n.alternative.url,
            "message": n.message,
            "host": self.host,
        })
    }
}

#[derive(Default)]
pub struct Nudges {
    list: Vec<Nudge>,
    pub on: bool,
    silenced: BTreeSet<String>,
    /// The products asked about this run.
    asked: BTreeSet<String>,
}

impl Nudges {
    pub fn new(list: Vec<Nudge>, on: bool, silenced: &str) -> Self {
        let silenced = silenced
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned);
        Self {
            list,
            on,
            silenced: silenced.collect(),
            asked: BTreeSet::new(),
        }
    }

    /// The entry for `url`: of those whose host and path fit, the one with the longest path
    /// pattern, so a product page beats its host-wide entry; the pack's order breaks a tie.
    fn matching(&self, url: &str) -> Option<(&Nudge, String)> {
        let (host, path) = host_and_path(url)?;
        let on_host = |n: &&Nudge| {
            let fits = |h: &String| host == *h || host.ends_with(&format!(".{h}"));
            n.hosts.iter().any(fits)
        };
        let rank = |n: &Nudge| -> Option<usize> {
            if n.paths.is_empty() {
                return Some(0);
            }
            let fit = n.paths.iter().filter(|p| glob(p, path));
            fit.map(|p| p.replace('*', "").len()).max()
        };
        let mut best: Option<(&Nudge, usize)> = None;
        for n in self.list.iter().filter(on_host) {
            if let Some(r) = rank(n)
                && best.is_none_or(|(_, b)| r > b)
            {
                best = Some((n, r));
            }
        }
        best.map(|(n, _)| (n, host))
    }

    /// A tab the user sees went to `url`: the card to show, if any. Asking counts for the run,
    /// whatever the answer.
    pub fn ask(&mut self, url: &str) -> Option<Card> {
        if !self.on {
            return None;
        }
        let (nudge, host) = self.matching(url)?;
        if self.silenced.contains(&nudge.id) || self.asked.contains(&nudge.id) {
            return None;
        }
        let card = Card {
            nudge: nudge.clone(),
            host,
        };
        self.asked.insert(card.nudge.id.clone());
        Some(card)
    }

    /// Product `id` may be asked about again (`on`), or never ("Don't ask again"). The ids
    /// silenced, for the store; none if `id` is not in the pack.
    pub fn set(&mut self, id: &str, on: bool) -> Option<String> {
        if !self.list.iter().any(|n| n.id == id) {
            return None;
        }
        if on {
            self.silenced.remove(id);
        } else {
            self.silenced.insert(id.to_owned());
        }
        Some(self.silenced.iter().cloned().collect::<Vec<_>>().join("\n"))
    }

    /// For Settings › Nudges: the switch and each product, with whether it may be asked about.
    pub fn json(&self) -> Value {
        let products: Vec<Value> = self
            .list
            .iter()
            .map(|n| json!({ "id": n.id, "product": n.product, "alternative": n.alternative.name, "on": !self.silenced.contains(&n.id) }))
            .collect();
        json!({ "on": self.on, "products": products })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACK: &str = r#"{ "nudges": [
        { "id": "suite", "product": "Suite", "hosts": ["paid.test"],
          "alternative": { "name": "Free", "url": "https://free.test/" } },
        { "id": "editor", "product": "Editor", "hosts": ["paid.test"], "paths": ["/products/editor*"],
          "alternative": { "name": "FreeEdit", "url": "https://free.test/edit" } },
        { "id": "editor-pro", "product": "Editor Pro", "hosts": ["paid.test"], "paths": ["/products/editor-pro*"],
          "alternative": { "name": "FreeEdit", "url": "https://free.test/edit" } },
        { "id": "words", "product": "Words", "hosts": ["office.test"], "paths": ["/*/365/words*"],
          "alternative": { "name": "FreeWords", "url": "https://free.test/words" } }
    ] }"#;

    fn nudges() -> Nudges {
        Nudges::new(from_pack(PACK).unwrap(), true, "")
    }

    fn id(n: &mut Nudges, url: &str) -> Option<String> {
        n.ask(url).map(|c| c.nudge.id)
    }

    #[test]
    fn the_most_specific_entry_wins() {
        let n = nudges();
        let m = |url| n.matching(url).map(|(n, host)| (n.id.clone(), host));
        assert_eq!(
            m("https://www.paid.test/"),
            Some(("suite".into(), "paid.test".into()))
        );
        assert_eq!(
            m("https://paid.test/products/editor.html?x=1").unwrap().0,
            "editor"
        );
        assert_eq!(
            m("https://paid.test/products/editor-pro/buy").unwrap().0,
            "editor-pro"
        );
        // A subdomain counts with its host; a look-alike does not.
        assert_eq!(
            m("https://shop.paid.test/products/editor").unwrap().0,
            "editor"
        );
        assert_eq!(m("https://notpaid.test/"), None);
        // A `*` inside a path stands for any segment (a locale).
        assert_eq!(m("https://office.test/en-us/365/words").unwrap().0, "words");
        assert_eq!(m("https://office.test/en-us/365/sheets"), None);
        // Only web pages.
        assert_eq!(m("renegade://settings/"), None);
    }

    #[test]
    fn once_a_run_per_product_never_when_silenced_or_switched_off() {
        let mut n = nudges();
        assert_eq!(
            id(&mut n, "https://paid.test/products/editor"),
            Some("editor".into())
        );
        assert_eq!(id(&mut n, "https://paid.test/products/editor#more"), None);
        // Another product on the same host is its own question.
        assert_eq!(id(&mut n, "https://paid.test/"), Some("suite".into()));

        let mut n = Nudges::new(from_pack(PACK).unwrap(), true, "editor\n");
        assert_eq!(id(&mut n, "https://paid.test/products/editor"), None);
        assert_eq!(n.set("words", false).as_deref(), Some("editor\nwords"));
        assert_eq!(id(&mut n, "https://office.test/de/365/words"), None);
        assert_eq!(n.set("editor", true).as_deref(), Some("words"));
        assert_eq!(
            id(&mut n, "https://paid.test/products/editor"),
            Some("editor".into())
        );
        assert_eq!(n.set("nonsense", false), None);

        let mut n = nudges();
        n.on = false;
        assert_eq!(id(&mut n, "https://paid.test/"), None);
    }

    #[test]
    fn the_card_says_where_the_user_was_going() {
        let card = nudges()
            .ask("https://www.paid.test/products/editor")
            .unwrap();
        let json = card.json();
        assert_eq!(json["host"], "paid.test");
        assert_eq!(json["alternative"], "FreeEdit");
        assert_eq!(json["url"], "https://free.test/edit");
    }

    #[test]
    fn a_bad_entry_fails_the_pack() {
        let base = json!({ "id": "x", "product": "X", "hosts": ["paid.test"],
            "alternative": { "name": "Y", "url": "https://free.test/" } });
        let with = |key: &str, value: Value| {
            let mut entry = base.clone();
            entry[key] = value;
            from_pack(&json!({ "nudges": [entry] }).to_string())
        };
        assert!(with("paths", json!(["/p*"])).is_ok());
        assert!(with("message", json!("Free instead.")).is_ok());
        let bad = [
            ("id", json!("X Y")),
            ("id", json!("")),
            ("product", json!(" ")),
            ("hosts", json!([])),
            ("hosts", json!(["https://paid.test"])),
            ("hosts", json!(["www.paid.test"])),
            ("hosts", json!(["test"])),
            ("paths", json!(["*"])),
            ("paths", json!(["/"])),
            (
                "alternative",
                json!({ "name": "Y", "url": "http://free.test/" }),
            ),
            (
                "alternative",
                json!({ "name": "Y", "url": "javascript:alert(1)" }),
            ),
            ("message", json!("")),
            ("tracking", json!(true)),
        ];
        for (key, value) in bad {
            assert!(with(key, value.clone()).is_err(), "{key}: {value}");
        }
        let twice = PACK.replace("\"editor-pro\"", "\"editor\"");
        assert!(from_pack(&twice).is_err());
    }

    #[test]
    fn globs() {
        assert!(glob("/a*", "/a"));
        assert!(glob("/a*", "/abc/d"));
        assert!(!glob("/a", "/ab"));
        assert!(glob("/*/x*", "/en/x.html"));
        assert!(!glob("/*/x*", "/en/y"));
        assert!(glob("/a*b", "/a-b"));
        assert!(!glob("/a*b", "/a-c"));
    }

    #[test]
    fn the_seed_pack_loads_and_names_every_product() {
        let list = from_pack(include_str!("../../../packs/nudges/nudges.json")).unwrap();
        let n = Nudges::new(list, true, "");
        let m = |url| n.matching(url).map(|(n, _)| n.id.clone());
        assert_eq!(
            m("https://www.adobe.com/products/photoshop.html").as_deref(),
            Some("photoshop")
        );
        assert_eq!(
            m("https://www.adobe.com/products/photoshop-lightroom.html").as_deref(),
            Some("lightroom")
        );
        assert_eq!(
            m("https://www.adobe.com/products/substance3d/apps/painter.html").as_deref(),
            Some("substance-painter")
        );
        assert_eq!(
            m("https://www.autodesk.com/products/autocad/overview").as_deref(),
            Some("autocad")
        );
        assert_eq!(
            m("https://www.microsoft.com/en-us/microsoft-365/excel").as_deref(),
            Some("excel")
        );
        assert_eq!(m("https://www.microsoft.com/en-us/windows"), None);
    }
}
