//! Compiling (docs/specs/recipes.md, "Compilation"): a site's recipes merged, pack → auto →
//! verifier → forge → user, and split by pipeline station. Filters go to Shield's recipe engine,
//! each restricted to its site; steps go to the page agent as data. Probes, headers, `forget`
//! and `prune` are carried for the stations that will apply them (the verifier, station 3, the
//! navigation, the body filter): compiled here, not yet applied.

use crate::{Forget, Guard, Headers, Probe, Prune, Recipe, Step};
use serde::Serialize;
use std::collections::BTreeMap;

/// What a set of recipes comes to, by station.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compiled {
    /// Filter rules in the filter syntax, one per line, each restricted to its recipe's site:
    /// a network rule without `domain=` gets the site's.
    pub filters: String,
    /// The page actions, recipe by recipe, in merge order.
    pub steps: Vec<SiteSteps>,
    /// By site: the verifier's extra probes, in merge order.
    pub probes: BTreeMap<String, Vec<Probe>>,
    /// By site: the headers, a later recipe's over an earlier one's.
    pub headers: BTreeMap<String, Headers>,
    /// By site: storage to forget, all recipes' together.
    pub forget: BTreeMap<String, Forget>,
    /// By site: JSON to prune, all recipes' together.
    pub prune: BTreeMap<String, Vec<Prune>>,
    /// By site: the player guard, a later recipe's over an earlier one's.
    pub guards: BTreeMap<String, Guard>,
    /// Patterns of documents loaded at their address as asked, all recipes' together (each
    /// within its recipe's site, as validated).
    pub asked: Vec<String>,
}

/// One recipe's page actions, for the frames of its site that its patterns match.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SiteSteps {
    pub id: String,
    pub site: String,
    #[serde(skip)]
    pub matches: Vec<String>,
    pub steps: Vec<Step>,
}

/// Compiles `recipes`, which have passed the validator and are switched on (one version per
/// site and origin, as the store keeps them).
pub fn compile(recipes: &[&Recipe]) -> Compiled {
    let mut ordered: Vec<&Recipe> = recipes.to_vec();
    ordered.sort_by(|a, b| (&a.site, a.origin, a.version).cmp(&(&b.site, b.origin, b.version)));
    let mut compiled = Compiled::default();
    let mut filters = Vec::new();
    for recipe in ordered {
        let site = &recipe.site;
        for filter in recipe.filters.iter().map(|f| f.trim()) {
            filters.push(restricted(filter, site));
        }
        if !recipe.steps.is_empty() {
            compiled.steps.push(SiteSteps {
                id: recipe.id.clone(),
                site: site.clone(),
                matches: recipe.matches.clone(),
                steps: recipe.steps.clone(),
            });
        }
        if !recipe.probes.is_empty() {
            let probes = compiled.probes.entry(site.clone()).or_default();
            probes.extend(recipe.probes.iter().cloned());
        }
        let headers = compiled.headers.entry(site.clone()).or_default();
        if let Some(referer) = &recipe.headers.referer {
            headers.referer = Some(referer.clone());
        }
        if let Some(agent) = &recipe.headers.user_agent {
            headers.user_agent = Some(agent.clone());
        }
        let forget = compiled.forget.entry(site.clone()).or_default();
        forget.cookies.extend(recipe.forget.cookies.iter().cloned());
        forget.local.extend(recipe.forget.local.iter().cloned());
        forget.session.extend(recipe.forget.session.iter().cloned());
        if !recipe.prune.is_empty() {
            let prune = compiled.prune.entry(site.clone()).or_default();
            prune.extend(recipe.prune.iter().cloned());
        }
        if let Some(guard) = &recipe.guard {
            compiled.guards.insert(site.clone(), guard.clone());
        }
        compiled.asked.extend(recipe.asked.iter().cloned());
    }
    compiled
        .headers
        .retain(|_, h| h.referer.is_some() || h.user_agent.is_some());
    compiled
        .forget
        .retain(|_, f| !(f.cookies.is_empty() && f.local.is_empty() && f.session.is_empty()));
    compiled.filters = filters.join("\n");
    compiled
}

/// A validated rule, restricted to `site`: cosmetic rules already name it; a network rule
/// without `domain=` gets it.
fn restricted(filter: &str, site: &str) -> String {
    let cosmetic = ["#@?#", "#?#", "#@#", "##"]
        .iter()
        .any(|m| filter.contains(m));
    if cosmetic {
        return filter.to_owned();
    }
    match filter.rsplit_once('$') {
        Some((_, options)) if options.split(',').any(|o| o.trim().starts_with("domain=")) => {
            filter.to_owned()
        }
        Some(_) => format!("{filter},domain={site}"),
        None => format!("{filter}$domain={site}"),
    }
}

/// Whether `url` falls under `pattern` (`<scheme>://<host>/<path>`): the scheme `*` or the same;
/// the host the same (whatever the port), or `*.` and a subdomain of it, or it itself; the path
/// with `*` for any characters.
pub fn url_matches(url: &str, pattern: &str) -> bool {
    let (Some((scheme, rest)), Some((pattern_scheme, pattern_rest))) =
        (url.split_once("://"), pattern.split_once("://"))
    else {
        return false;
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    // A port is not part of the host a pattern names.
    let host = host.split(':').next().unwrap_or(host);
    let (pattern_host, pattern_path) =
        pattern_rest.split_at(pattern_rest.find('/').unwrap_or(pattern_rest.len()));
    let scheme_ok =
        pattern_scheme == "*" && matches!(scheme, "http" | "https") || pattern_scheme == scheme;
    let host_ok = match pattern_host.strip_prefix("*.") {
        Some(base) => {
            host == base
                || host
                    .strip_suffix(base)
                    .is_some_and(|sub| sub.ends_with('.'))
        }
        None => host == pattern_host,
    };
    scheme_ok && host_ok && glob(path, pattern_path)
}

/// `*` for any characters, everything else itself.
fn glob(text: &str, pattern: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    for (n, part) in parts.iter().enumerate() {
        if n == parts.len() - 1 {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, Origin, validate};
    use serde_json::json;

    fn recipe(origin: Origin, version: u32, changes: serde_json::Value) -> Recipe {
        let mut value = json!({
            "id": Recipe::id_for(origin, "news.example", version),
            "site": "news.example",
            "origin": origin,
            "version": version,
            "created": "2026-11-24",
        });
        for (key, change) in changes.as_object().unwrap() {
            value[key] = change.clone();
        }
        let limits = Limits::from_json(include_str!(
            "../../../packs/shield-core/recipe-limits.json"
        ))
        .unwrap();
        validate(&value.to_string(), &limits).unwrap()
    }

    #[test]
    fn recipes_merge_pack_auto_verifier_forge_user_later_over_earlier() {
        let user = recipe(
            Origin::User,
            2,
            json!({
                "steps": [{ "do": "remove", "sel": ".user" }],
                "headers": { "referer": "https://duckduckgo.com/" },
            }),
        );
        let pack = recipe(
            Origin::Pack,
            1,
            json!({
                "steps": [{ "do": "remove", "sel": ".pack" }],
                "headers": { "referer": "https://www.bing.com/" },
                "forget": { "cookies": ["promo"] },
            }),
        );
        let forge = recipe(
            Origin::Forge,
            1,
            json!({ "steps": [{ "do": "remove", "sel": ".forge" }], "forget": { "local": ["count"] } }),
        );
        let auto = recipe(
            Origin::Auto,
            3,
            json!({ "steps": [{ "do": "remove", "sel": ".auto" }] }),
        );
        let compiled = compile(&[&user, &pack, &forge, &auto]);
        let order: Vec<&str> = compiled
            .steps
            .iter()
            .map(|s| s.steps[0].sel.as_deref().unwrap())
            .collect();
        assert_eq!(order, [".pack", ".auto", ".forge", ".user"]);
        assert_eq!(
            compiled.headers["news.example"].referer.as_deref(),
            Some("https://duckduckgo.com/")
        );
        let forget = &compiled.forget["news.example"];
        assert_eq!(
            (forget.cookies.as_slice(), forget.local.as_slice()),
            (&["promo".to_owned()][..], &["count".to_owned()][..])
        );
    }

    #[test]
    fn every_rule_is_restricted_to_its_site() {
        let one = recipe(
            Origin::User,
            1,
            json!({
                "filters": [
                    "||ads.example^",
                    "||tracker.example^$third-party",
                    "@@||cdn.example/a.js$script,domain=news.example",
                    "news.example##.ad",
                ],
            }),
        );
        let compiled = compile(&[&one]);
        assert_eq!(
            compiled.filters,
            "||ads.example^$domain=news.example\n\
             ||tracker.example^$third-party,domain=news.example\n\
             @@||cdn.example/a.js$script,domain=news.example\n\
             news.example##.ad"
        );
        // So they apply on the site, and nowhere else.
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(compiled.filters.clone(), Default::default());
        let engine = adblock::Engine::new_with_filter_set(set);
        let asked = |page: &str| {
            let request =
                adblock::request::Request::new("https://ads.example/x.js", page, "script", "GET")
                    .unwrap();
            engine.check_network_request(&request).should_block()
        };
        assert!(asked("https://www.news.example/story"));
        assert!(!asked("https://other.example/"));
    }

    #[test]
    fn patterns_match_like_extensions_patterns() {
        assert!(url_matches(
            "https://www.news.example/a/b",
            "*://*.news.example/*"
        ));
        assert!(url_matches("http://news.example/", "*://*.news.example/*"));
        assert!(!url_matches(
            "https://news.example.evil.example/",
            "*://*.news.example/*"
        ));
        assert!(!url_matches(
            "https://evilnews.example/",
            "*://*.news.example/*"
        ));
        assert!(url_matches(
            "https://news.example/feed?x=1",
            "https://news.example/feed*"
        ));
        assert!(!url_matches(
            "http://news.example/feed",
            "https://news.example/feed*"
        ));
        assert!(!url_matches(
            "https://news.example/other",
            "*://news.example/feed*"
        ));
        assert!(url_matches(
            "https://news.example/a/x/b",
            "*://news.example/a/*/b"
        ));
        assert!(!url_matches("ftp://news.example/", "*://news.example/*"));
        assert!(url_matches(
            "http://news.example:8080/feed",
            "*://news.example/feed*"
        ));
    }
}
