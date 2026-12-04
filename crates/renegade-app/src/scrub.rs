//! Scrub (docs/specs/site-data-and-vault.md, part 1): a site's data cleared in one click, in the
//! tab's own persona. Storage and service workers per origin through DevTools
//! (`Storage.clearDataForOrigin`, S8); cookies by listing the persona's (`Storage.getCookies`) and
//! deleting each of the site's (`Network.deleteCookies`), since clearing an origin's cookies leaves
//! those set on its parent domain (S8, "Found in M4"); the HTTP cache only for the whole persona
//! (D17: `Network.clearBrowserCache`); site fixes and the history for the site in Renegade's own
//! stores. Then the page loads again, past the cache.

use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What a scrub clears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct What {
    /// The persona's whole HTTP cache (no single site's can be, D17).
    pub cache: bool,
    /// Local storage, IndexedDB, Cache Storage and the other storage a page keeps.
    pub storage: bool,
    pub service_workers: bool,
    /// Signs the site out.
    pub cookies: bool,
    /// Its recipes.
    pub site_fixes: bool,
    /// Renegade's history of it.
    pub history: bool,
}

/// The built-in presets, by name.
pub fn preset(name: &str) -> Option<What> {
    Some(match name {
        // The default for one click: everything but the cookies, so the site keeps you signed in.
        // The cache is the reload's, past it, not the persona's (D17).
        "devRefresh" => What {
            storage: true,
            service_workers: true,
            ..What::default()
        },
        "signOut" => What {
            cookies: true,
            ..What::default()
        },
        "forgetSite" => What {
            storage: true,
            service_workers: true,
            cookies: true,
            site_fixes: true,
            history: true,
            ..What::default()
        },
        _ => return None,
    })
}

impl What {
    /// From the options' check boxes (`{ cache, storage, serviceWorkers, cookies, siteFixes,
    /// history }`); a missing one is off.
    pub fn from_json(body: &Value) -> Self {
        let on = |name: &str| body[name].as_bool().unwrap_or(false);
        Self {
            cache: on("cache"),
            storage: on("storage"),
            service_workers: on("serviceWorkers"),
            cookies: on("cookies"),
            site_fixes: on("siteFixes"),
            history: on("history"),
        }
    }

    /// As the options' check boxes name it (the inverse of [`What::from_json`]).
    pub fn to_json(self) -> Value {
        json!({
            "cache": self.cache,
            "storage": self.storage,
            "serviceWorkers": self.service_workers,
            "cookies": self.cookies,
            "siteFixes": self.site_fixes,
            "history": self.history,
        })
    }

    /// Everything `self` or `other` clears.
    pub fn and(self, other: What) -> What {
        What {
            cache: self.cache || other.cache,
            storage: self.storage || other.storage,
            service_workers: self.service_workers || other.service_workers,
            cookies: self.cookies || other.cookies,
            site_fixes: self.site_fixes || other.site_fixes,
            history: self.history || other.history,
        }
    }

    /// The DevTools commands that clear it for `origins`, as (method, params).
    pub fn commands(&self, origins: &[String]) -> Vec<(&'static str, String)> {
        let mut types = Vec::new();
        if self.storage {
            types.extend([
                "local_storage",
                "indexeddb",
                "cache_storage",
                "file_systems",
                "websql",
                "shared_storage",
                "storage_buckets",
            ]);
        }
        if self.service_workers {
            types.push("service_workers");
        }
        let mut commands = Vec::new();
        if !types.is_empty() {
            let types = types.join(",");
            for origin in origins {
                let params = json!({ "origin": origin, "storageTypes": types });
                commands.push(("Storage.clearDataForOrigin", params.to_string()));
            }
        }
        if self.cache {
            commands.push(("Network.clearBrowserCache", "{}".to_owned()));
        }
        // The persona's cookies, for `cookie_deletes`.
        if self.cookies {
            commands.push((LIST_COOKIES, "{}".to_owned()));
        }
        commands
    }
}

/// The command that lists the persona's cookies.
pub const LIST_COOKIES: &str = "Storage.getCookies";

/// The `Network.deleteCookies` parameters that delete `site`'s cookies, among those a
/// `Storage.getCookies` answer lists: set for the site itself or any host under it.
pub fn cookie_deletes(site: &str, listed: &str) -> Vec<String> {
    let answer: Value = serde_json::from_str(listed).unwrap_or(Value::Null);
    let cookies = answer["cookies"].as_array().map_or(&[][..], Vec::as_slice);
    let of_site = |domain: &str| {
        let domain = domain.trim_start_matches('.');
        domain == site || domain.ends_with(&format!(".{site}"))
    };
    let deletes = cookies
        .iter()
        .filter(|c| of_site(c["domain"].as_str().unwrap_or_default()));
    deletes
        .map(|c| {
            let mut params = json!({ "name": c["name"], "domain": c["domain"], "path": c["path"] });
            if let Some(key) = c.get("partitionKey") {
                params["partitionKey"] = key.clone();
            }
            params.to_string()
        })
        .collect()
}

/// `scheme://host[:port]` of a web address.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// The origins of `site` among `urls` (the tab's page, its requests, the history's pages): every
/// one Renegade knows it has used, without repeats. ponytail: an origin of the site seen nowhere
/// in those keeps its data; the storage manager (M4) will list the origins the persona keeps.
pub fn origins<'a>(site: &str, urls: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut origins: Vec<String> = urls
        .filter(|url| renegade_shield::site(url).as_deref() == Some(site))
        .filter_map(origin)
        .collect();
    origins.sort();
    origins.dedup();
    origins
}

/// The bytes an answer of `Storage.getUsageAndQuota` says the origin uses.
pub fn usage(result: &str) -> u64 {
    let answer: Value = serde_json::from_str(result).unwrap_or(Value::Null);
    answer["usage"]
        .as_f64()
        .map_or(0, |bytes| bytes.max(0.0) as u64)
}

/// The rules for one site (spec: "Rules that run by themselves", and the default preset per
/// site).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    /// The preset the Scrub button runs on the site, instead of Dev refresh.
    pub default: Option<String>,
    /// The preset run when the site's last tab in a persona closes.
    pub on_close: Option<String>,
    /// Every load of the site past the cache: its tabs run with the cache disabled.
    pub never_cache: bool,
    /// Cookies and storage last only while the site has a tab open in the persona.
    pub keep_nothing: bool,
}

/// The rules per site and the presets the user saved: setting `scrub.rules`, as JSON.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub sites: BTreeMap<String, Rule>,
    /// By name, in the order saved.
    pub presets: Vec<(String, What)>,
}

/// What "Keep nothing" clears when the site's last tab closes.
const KEEP_NOTHING: What = What {
    cache: false,
    storage: true,
    service_workers: true,
    cookies: true,
    site_fixes: false,
    history: false,
};

impl Rules {
    /// From the setting; anything unreadable is left out.
    pub fn from_json(text: &str) -> Self {
        let json: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let name = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let sites = json["sites"].as_object().into_iter().flatten();
        let sites = sites.map(|(site, r)| {
            let rule = Rule {
                default: name(&r["default"]),
                on_close: name(&r["onClose"]),
                never_cache: r["neverCache"].as_bool().unwrap_or(false),
                keep_nothing: r["keepNothing"].as_bool().unwrap_or(false),
            };
            (site.clone(), rule)
        });
        let presets = json["presets"].as_array().into_iter().flatten();
        let presets =
            presets.filter_map(|p| Some((name(&p["name"])?, What::from_json(&p["what"]))));
        Self {
            sites: sites.filter(|(_, r)| *r != Rule::default()).collect(),
            presets: presets.collect(),
        }
    }

    pub fn to_json(&self) -> Value {
        let sites: serde_json::Map<String, Value> = (self.sites.iter())
            .map(|(site, r)| (site.clone(), rule_json(r)))
            .collect();
        let presets: Vec<Value> = (self.presets.iter())
            .map(|(name, what)| json!({ "name": name, "what": what.to_json() }))
            .collect();
        json!({ "sites": sites, "presets": presets })
    }

    /// A preset by name: a built-in one, or one the user saved.
    pub fn preset(&self, name: &str) -> Option<What> {
        preset(name).or_else(|| {
            (self.presets.iter())
                .find(|(n, _)| n == name)
                .map(|(_, w)| *w)
        })
    }

    /// The site's rule (the default rule when it has none).
    pub fn rule(&self, site: &str) -> Rule {
        self.sites.get(site).cloned().unwrap_or_default()
    }

    /// Sets the site's rule; the default rule is no rule.
    pub fn set_rule(&mut self, site: &str, rule: Rule) {
        match rule == Rule::default() {
            true => self.sites.remove(site),
            false => self.sites.insert(site.to_owned(), rule),
        };
    }

    /// What the Scrub button clears on `site`.
    pub fn button(&self, site: &str) -> What {
        let default = self.rule(site).default;
        let chosen = default.and_then(|name| self.preset(&name));
        chosen.or_else(|| preset("devRefresh")).unwrap_or_default()
    }

    /// What is cleared when the site's last tab in a persona closes, if anything.
    pub fn on_close(&self, site: &str) -> Option<What> {
        let rule = self.rule(site);
        let chosen = rule.on_close.and_then(|name| self.preset(&name));
        let kept = rule.keep_nothing.then_some(KEEP_NOTHING);
        match (chosen, kept) {
            (Some(a), Some(b)) => Some(a.and(b)),
            (a, b) => a.or(b),
        }
    }
}

/// A rule as the Scrub panel and the setting name it.
pub fn rule_json(rule: &Rule) -> Value {
    json!({
        "default": rule.default,
        "onClose": rule.on_close,
        "neverCache": rule.never_cache,
        "keepNothing": rule.keep_nothing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_clear_what_they_say() {
        let origins = [
            "https://a.example".to_owned(),
            "https://www.a.example".to_owned(),
        ];
        let dev = preset("devRefresh").unwrap().commands(&origins);
        assert_eq!(dev.len(), 2);
        assert!(dev.iter().all(|(m, _)| *m == "Storage.clearDataForOrigin"));
        assert!(dev[0].1.contains("local_storage") && dev[0].1.contains("service_workers"));
        assert!(!dev[0].1.contains("cookies"));
        let out = preset("signOut").unwrap().commands(&origins);
        assert_eq!(out, [(LIST_COOKIES, "{}".to_owned())]);
        let forget = preset("forgetSite").unwrap();
        assert!(forget.history && forget.site_fixes && forget.cookies && !forget.cache);
        assert_eq!(preset("nothing"), None);
        // The persona's cache, once, whatever the origins.
        let cache = What {
            cache: true,
            ..What::default()
        }
        .commands(&origins);
        assert_eq!(cache, [("Network.clearBrowserCache", "{}".to_owned())]);
        assert!(What::default().commands(&origins).is_empty());
    }

    #[test]
    fn a_sites_origins_are_those_seen() {
        let urls = [
            "https://www.a.example/page?x=1",
            "https://a.example/",
            "https://cdn.a.example/x.js",
            "http://a.example:8080/",
            "https://other.example/",
            "https://www.a.example/again",
            "renegade://newtab/",
        ];
        assert_eq!(
            origins("a.example", urls.into_iter()),
            [
                "http://a.example:8080",
                "https://a.example",
                "https://cdn.a.example",
                "https://www.a.example"
            ]
        );
        assert_eq!(usage(r#"{"usage": 311561, "quota": 1e9}"#), 311_561);
        // The site's cookies, its parent-domain ones too; never another site's.
        let listed = r#"{"cookies": [
            {"name": "host", "domain": "www.a.example", "path": "/"},
            {"name": "domain", "domain": ".a.example", "path": "/"},
            {"name": "other", "domain": ".nota.example", "path": "/"},
            {"name": "x", "domain": ".other.example", "path": "/x"}
        ]}"#;
        let deletes: Vec<Value> = cookie_deletes("a.example", listed)
            .iter()
            .map(|d| serde_json::from_str(d).unwrap())
            .collect();
        assert_eq!(
            deletes,
            [
                json!({ "name": "host", "domain": "www.a.example", "path": "/" }),
                json!({ "name": "domain", "domain": ".a.example", "path": "/" }),
            ]
        );
        assert!(cookie_deletes("a.example", "nonsense").is_empty());
        assert_eq!(usage("not json"), 0);
    }

    #[test]
    fn rules_and_saved_presets_round_trip_and_choose_what_runs() {
        let mut rules = Rules::default();
        rules.presets.push((
            "Wipe".into(),
            What {
                storage: true,
                cookies: true,
                ..What::default()
            },
        ));
        rules.set_rule(
            "a.example",
            Rule {
                default: Some("signOut".into()),
                on_close: Some("Wipe".into()),
                never_cache: true,
                keep_nothing: false,
            },
        );
        rules.set_rule(
            "b.example",
            Rule {
                keep_nothing: true,
                ..Rule::default()
            },
        );
        let again = Rules::from_json(&rules.to_json().to_string());
        assert_eq!(again, rules);
        // The button: the site's default, else Dev refresh.
        assert_eq!(rules.button("a.example"), preset("signOut").unwrap());
        assert_eq!(rules.button("c.example"), preset("devRefresh").unwrap());
        // On close: the chosen preset, or keep nothing's storage, workers and cookies.
        assert!(rules.on_close("a.example").unwrap().cookies);
        let b = rules.on_close("b.example").unwrap();
        assert!(b.storage && b.service_workers && b.cookies && !b.history);
        assert_eq!(rules.on_close("c.example"), None);
        // A rule set back to nothing is gone; junk reads as nothing.
        rules.set_rule("b.example", Rule::default());
        assert!(!rules.sites.contains_key("b.example"));
        assert_eq!(Rules::from_json("not json"), Rules::default());
    }
}
