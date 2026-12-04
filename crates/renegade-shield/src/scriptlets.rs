//! Layer 3's scriptlets (docs/specs/shield.md): a filter rule `example.com##+js(name, args…)`
//! runs a small script from the `shield-core` pack (`scriptlets.json`, uBlock Origin's) in the
//! site's pages before any of their own scripts, to defuse what an ad or anti-adblock script
//! relies on: a property that throws when read, a timer that never fires, a JSON field pruned.
//!
//! They must run before the page's first script, which no answer from the app can: a round trip
//! comes after the first paint (`agent`). So the rules travel with each tab ([`Shield::page_rules`],
//! a few hundred KB) and are matched where the page is, in the renderer process, by an `adblock`
//! engine of their own ([`injection`]), cached per process. The renderer also knows where the
//! user paused Shield ([`Shield::page_state`]), so a pause takes the scriptlets back on the next
//! load: the ladder is `scriptlet → none`.
//!
//! uBlock Origin keeps some scriptlets (`trusted-…`) for its own lists: those run only from
//! lists the `lists` pack marks trusted, and from pack recipes (permission bit 0, [`TRUSTED`]).

use crate::{Error, Shield, page_key, site};
use adblock::{
    lists::{FilterSet, ParseOptions},
    resources::{PermissionMask, Resource},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::PoisonError,
};

/// The permission uBlock Origin's trusted scriptlets need: the `scriptlets` tool gives
/// `requiresTrust` this bit.
pub const TRUSTED: PermissionMask = PermissionMask::from_bits(1);

/// Scriptlet rules (`##+js(…)`) and their exceptions (`#@#+js(…)`), one per line: those from
/// trusted lists apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub trusted: String,
    pub other: String,
}

/// The scriptlet rules and exceptions in a filter list's text.
pub fn rules_in(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| line.contains("#+js("))
}

/// The `shield-core` pack's `scriptlets.json`: `adblock` resources, as for stand-ins.
pub fn resources(json: &str) -> Result<Vec<Resource>, Error> {
    let pack: Value =
        serde_json::from_str(json).map_err(|_| Error::Pack("scriptlets.json is not JSON"))?;
    serde_json::from_value(pack["resources"].clone())
        .map_err(|_| Error::Pack("scriptlets.json: unreadable resources"))
}

impl Shield {
    /// The filter lists' layer 3 rules, from now on: scriptlets for new tabs, HTML filtering for
    /// the documents to come.
    pub fn set_layer3_rules(&self, rules: crate::ListRules) {
        self.set_html_rules(&rules.html);
        self.set_list_scriptlets(rules.scriptlets);
    }

    /// The filter lists' scriptlet rules, from now on (new tabs get them).
    pub fn set_list_scriptlets(&self, rules: Rules) {
        let mut scriptlets = self
            .scriptlets
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        scriptlets.0 = rules;
        self.page_rules_changed(&scriptlets.0, &scriptlets.1);
    }

    /// The recipes' scriptlet rules (already restricted to their sites), from now on.
    pub(crate) fn set_recipe_scriptlets(&self, rules: String) {
        let mut scriptlets = self
            .scriptlets
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        scriptlets.1 = rules;
        self.page_rules_changed(&scriptlets.0, &scriptlets.1);
    }

    fn page_rules_changed(&self, lists: &Rules, recipes: &str) {
        // ponytail: recipes' scriptlets count as untrusted: only pack recipes may use trusted
        // ones, and none exists before the packs channel.
        let rules = match lists.trusted.is_empty() && lists.other.is_empty() && recipes.is_empty() {
            true => String::new(),
            false => {
                let other = [lists.other.as_str(), recipes].join("\n");
                json!({ "trusted": lists.trusted, "other": other }).to_string()
            }
        };
        *self
            .page_rules
            .write()
            .unwrap_or_else(PoisonError::into_inner) = rules;
    }

    /// What a new tab carries for [`injection`]: the scriptlet rules, as JSON (empty when
    /// there are none).
    pub fn page_rules(&self) -> String {
        self.page_rules
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// What every page's renderer must know at once for [`injection`]: where Shield is paused
    /// (empty where nowhere).
    pub fn page_state(&self) -> String {
        let sites = self.paused.read().unwrap_or_else(PoisonError::into_inner);
        let pages = self
            .paused_pages
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let mut sites: Vec<&String> = sites.iter().collect();
        let mut pages: Vec<&String> = pages.iter().collect();
        sites.sort();
        pages.sort();
        match sites.is_empty() && pages.is_empty() {
            true => String::new(),
            false => json!({ "sites": sites, "pages": pages }).to_string(),
        }
    }
}

/// An engine of the scriptlet rules a renderer process was given, and the scriptlets' function
/// names, for the ledger.
struct Matcher {
    key: u64,
    engine: adblock::Engine,
    names: HashMap<String, String>,
}

/// How much of a scriptlet's arguments the ledger keeps.
const LEDGER_ARGS: usize = 160;

thread_local! {
    static MATCHER: RefCell<Option<Matcher>> = const { RefCell::new(None) };
}

/// In a renderer process: the scriptlets to run in a frame showing `frame` of a page showing
/// `page`, before anything else (the code), and what they are, for the ledger (a JSON list of
/// names such as `scriptlet: set-constant("ads", "false")`). `resources` is the pack's
/// `scriptlets.json`, `rules` what the tab carries ([`Shield::page_rules`]), `state` where
/// Shield is paused ([`Shield::page_state`]). `None` where there is nothing to run.
pub fn injection(
    resources: &str,
    rules: &str,
    state: &str,
    page: &str,
    frame: &str,
) -> Option<(String, String)> {
    if rules.is_empty()
        || !crate::is_http(frame)
        || paused(state, if page.is_empty() { frame } else { page })
    {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    rules.hash(&mut hasher);
    let key = hasher.finish();
    MATCHER.with_borrow_mut(|cached| {
        if cached.as_ref().is_none_or(|m| m.key != key) {
            *cached = Some(matcher(resources, rules, key)?);
        }
        let matcher = cached.as_ref()?;
        let script = matcher.engine.url_cosmetic_resources(frame).injected_script;
        if script.is_empty() {
            return None;
        }
        let ran = invocations(&script).map(|call| {
            let name = call.split('(').next().unwrap_or_default();
            let scriptlet = matcher.names.get(name).map_or(name, String::as_str);
            let args = &call[name.len()..];
            // Some arguments are whole scripts: the ledger keeps their start.
            let args = match args.char_indices().nth(LEDGER_ARGS) {
                Some((at, _)) => format!("{}…)", &args[..at]),
                None => args.to_owned(),
            };
            format!("scriptlet: {}{args}", scriptlet.trim_end_matches(".js"))
        });
        let ran: Vec<String> = ran.collect();
        // The scriptlets' functions stay out of the page's global scope; uBlock Origin's
        // `scriptletGlobals` is theirs.
        let code = format!("(function () {{\nconst scriptletGlobals = {{}};\n{script}}})();\n");
        Some((code, Value::from(ran).to_string()))
    })
}

fn matcher(resources: &str, rules: &str, key: u64) -> Option<Matcher> {
    let rules: Value = serde_json::from_str(rules).ok()?;
    let mut set = FilterSet::new(false);
    let trusted = ParseOptions {
        permissions: TRUSTED,
        ..Default::default()
    };
    set.add_filter_list(
        rules["trusted"].as_str().unwrap_or_default().to_owned(),
        trusted,
    );
    set.add_filter_list(
        rules["other"].as_str().unwrap_or_default().to_owned(),
        ParseOptions::default(),
    );
    let mut engine = adblock::Engine::new_with_filter_set(set);
    let resources = self::resources(resources).ok()?;
    let names = resources
        .iter()
        .filter(|r| r.name.ends_with(".js"))
        .filter_map(|r| {
            use base64::{Engine as _, prelude::BASE64_STANDARD};
            let content = BASE64_STANDARD.decode(&r.content).ok()?;
            let content = String::from_utf8(content).ok()?;
            let function = content.strip_prefix("function ")?.split('(').next()?.trim();
            Some((function.to_owned(), r.name.clone()))
        })
        .collect();
    engine.use_resources(resources);
    Some(Matcher { key, engine, names })
}

/// The scriptlet calls in `adblock`'s injected script: each in a `try { … } catch ( e ) { }`.
fn invocations(script: &str) -> impl Iterator<Item = &str> {
    script.split("try {\n").skip(1).filter_map(|block| {
        block
            .split_once("\n} catch ( e ) { }")
            .map(|(call, _)| call.trim())
    })
}

/// Whether `state` pauses Shield on the page at `page`.
fn paused(state: &str, page: &str) -> bool {
    let Ok(state) = serde_json::from_str::<Value>(state) else {
        return false;
    };
    let has = |key: &str, value: &str| {
        state[key]
            .as_array()
            .is_some_and(|all| all.iter().any(|v| v.as_str() == Some(value)))
    };
    site(page).is_some_and(|site| has("sites", &site)) || has("pages", page_key(page))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACK: &str = include_str!("../../../packs/shield-core/scriptlets.json");
    const PAGE: &str = "https://news.example/story";

    fn shield_rules(trusted: &str, other: &str) -> String {
        let shield = Shield::new(adblock::Engine::default(), []);
        shield.set_list_scriptlets(Rules {
            trusted: trusted.into(),
            other: other.into(),
        });
        shield.page_rules()
    }

    #[test]
    fn a_sites_scriptlets_run_there_with_what_they_need() {
        let rules = shield_rules(
            "",
            "news.example##+js(set-constant, adsEnabled, false)\n\
             news.example##+js(aopr, adLoader)\n\
             other.example##+js(nowoif)",
        );
        let (code, ran) = injection(PACK, &rules, "{}", PAGE, PAGE).unwrap();
        // The scriptlets, their helpers, and the calls, in a scope of their own.
        assert!(code.starts_with("(function () {\nconst scriptletGlobals = {};\n"));
        assert!(code.contains("function setConstant(") && code.contains("function safeSelf("));
        assert!(code.contains("setConstant(\"adsEnabled\", \"false\")"));
        assert!(code.contains("abortOnPropertyRead(\"adLoader\")"));
        assert!(!code.contains("noWindowOpenIf("));
        let ran: Vec<String> = serde_json::from_str(&ran).unwrap();
        assert!(ran.contains(&"scriptlet: set-constant(\"adsEnabled\", \"false\")".to_owned()));
        assert!(ran.contains(&"scriptlet: abort-on-property-read(\"adLoader\")".to_owned()));
        // A frame of another site gets its own; one with none gets nothing.
        assert!(injection(PACK, &rules, "{}", PAGE, "https://other.example/f").is_some());
        assert_eq!(
            injection(PACK, &rules, "{}", PAGE, "https://third.example/"),
            None
        );
        assert_eq!(injection(PACK, "", "{}", PAGE, PAGE), None);
    }

    #[test]
    fn trusted_scriptlets_need_a_trusted_list_and_exceptions_hold() {
        let cookie = "news.example##+js(trusted-set-cookie, consent, yes)";
        let untrusted = shield_rules("", cookie);
        assert_eq!(injection(PACK, &untrusted, "{}", PAGE, PAGE), None);
        let trusted = shield_rules(cookie, "");
        let (code, _) = injection(PACK, &trusted, "{}", PAGE, PAGE).unwrap();
        assert!(code.contains("trustedSetCookie("));
        let excepted = shield_rules(
            "",
            "news.example##+js(aopr, adLoader)\nnews.example#@#+js(aopr, adLoader)",
        );
        assert_eq!(injection(PACK, &excepted, "{}", PAGE, PAGE), None);
    }

    #[test]
    fn a_pause_on_the_site_or_the_page_takes_them_back() {
        let rules = shield_rules("", "news.example##+js(aopr, adLoader)");
        let shield = Shield::new(adblock::Engine::default(), []);
        shield.set_paused("news.example", true);
        assert_eq!(
            injection(PACK, &rules, &shield.page_state(), PAGE, PAGE),
            None
        );
        // A frame is paused with its page.
        assert_eq!(
            injection(
                PACK,
                &rules,
                &shield.page_state(),
                PAGE,
                "https://news.example/f"
            ),
            None
        );
        // A cross-site frame in its own process knows its page only as the top page's origin
        // (`location.ancestorOrigins`, D41): the site's pause reaches it too.
        let in_frame = shield_rules("", "ads.example##+js(aopr, adLoader)");
        let (top, frame) = ("https://news.example", "https://ads.example/f");
        assert_eq!(
            injection(PACK, &in_frame, &shield.page_state(), top, frame),
            None
        );
        assert!(injection(PACK, &in_frame, "", top, frame).is_some());
        shield.set_paused("news.example", false);
        shield.set_page_paused("https://news.example/story#top", true);
        assert_eq!(
            injection(PACK, &rules, &shield.page_state(), PAGE, PAGE),
            None
        );
        assert!(
            injection(
                PACK,
                &rules,
                &shield.page_state(),
                "https://news.example/other",
                PAGE
            )
            .is_some()
        );
        assert!(injection(PACK, &rules, "not json", PAGE, PAGE).is_some());
    }

    #[test]
    fn rules_in_a_list_are_its_scriptlet_lines() {
        let list =
            "||ads.example^\nexample.com##.ad\nexample.com##+js(aopr, x)\nexample.com#@#+js()\n";
        assert_eq!(
            rules_in(list).collect::<Vec<_>>(),
            ["example.com##+js(aopr, x)", "example.com#@#+js()"]
        );
        assert!(resources(PACK).unwrap().len() > 100);
    }
}
