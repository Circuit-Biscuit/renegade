//! Shield (docs/specs/shield.md): no ads, no trackers. So far layer 1, the network: the filter
//! lists of the `lists` pack, compiled by Brave's `adblock` crate (D4) into one engine, decide
//! about every request a tab or its workers make (pipeline station 2, ARCHITECTURE §8); and
//! layer 2, the document: the lists' cosmetic rules hide what they name in the page, through
//! the page agent ([`agent`], station 6). Site recipes (`renegade-recipes`) come before both
//! for their sites: their rules over the lists', their steps run by the agent.
//!
//! Threads: [`Shield::check`] runs on the engine's IO thread, for every request, in
//! microseconds. Downloaded lists are saved and compiled on a thread of their own
//! ([`Compiler`]); the new engine takes over while pages keep loading.
//!
//! The ladder (rule 7) for layer 1 is `block → redirect → allow + hide → allow`. Built so far:
//! a request is blocked; a rule's `$redirect` answers it with a stand-in from the `shield-core`
//! pack; the integrity allowlist, or the user pausing Shield on the site, lets it through.
#![forbid(unsafe_code)]

pub mod agent;
mod body;
pub mod consent;
pub mod fixture;
mod lists;
pub mod reinsert;
pub mod scriptlets;
pub mod sponsorblock;
pub mod sponsored;
mod tracking;
pub mod verifier;

pub use body::html_rules_in;
pub use lists::{Compiler, Error, ListInfo, ListRules, Lists, check_list, index};
pub use tracking::{Unwrap, pixel, unwraps};

pub use adblock::resources::Resource;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use renegade_engine::{Request, ResourceKind, Rewrite, StandIn, Verdict};
use renegade_recipes::{Compiled, SiteSteps, url_matches};
use std::{
    collections::HashSet,
    sync::{Arc, PoisonError, RwLock},
};

/// Layer 1, shared by the engine's IO thread (which asks) and the app (which updates it).
pub struct Shield {
    engine: RwLock<adblock::Engine>,
    /// Sites (registrable domains) where the user paused Shield: nothing on their pages is
    /// blocked.
    paused: RwLock<HashSet<String>>,
    /// Pages (URLs without their fragment) where the user paused Shield, for this run only.
    paused_pages: RwLock<HashSet<String>>,
    /// Documents' addresses Shield loads as asked, for this run: the verifier found the page
    /// broken without the parameters Shield took off.
    kept: RwLock<HashSet<String>>,
    /// The stand-ins `$redirect` rules name, given to every engine that takes over.
    stand_ins: RwLock<Vec<Resource>>,
    /// The integrity allowlist: requests no list may block (CAPTCHAs, payments, sign-in).
    integrity: RwLock<adblock::Engine>,
    /// The `shield-core` pack's tracking parameters (`$removeparam` rules), taken off after the
    /// lists' own.
    params: RwLock<adblock::Engine>,
    /// The `shield-core` pack's redirect trackers.
    unwraps: RwLock<Vec<Unwrap>>,
    /// Layer 2's list-free heuristics, checked (see [`agent::heuristics`]), for new tabs.
    heuristics: RwLock<serde_json::Value>,
    /// Cookie Monster's tables (see [`consent::tables`]), for new tabs.
    consent: RwLock<serde_json::Value>,
    recipes: RwLock<Recipes>,
    /// Layer 3's scriptlet rules: the lists', the recipes' (see [`scriptlets`]).
    scriptlets: RwLock<(scriptlets::Rules, String)>,
    /// Them, as new tabs carry them ([`Shield::page_rules`]).
    page_rules: RwLock<String>,
    /// Layer 3's HTML filtering rules (see [`body`]).
    html: RwLock<body::Html>,
    /// The verifier's anti-adblock wall phrases (see [`verifier::walls`]), for new tabs.
    walls: RwLock<serde_json::Value>,
    /// The sites each owner serves its own code from (see [`reinsert::owners`]).
    owners: RwLock<reinsert::Owners>,
    /// The `shield-core` pack's sponsored content rules (`sponsored.txt`): cosmetic rules for
    /// what the lists leave, joined with theirs.
    sponsored: RwLock<adblock::Engine>,
    /// SponsorBlock: the `shield-core` pack's part, as the packs channel gives it, and the
    /// user's choice; what frames get is the pack as that choice leaves it
    /// ([`sponsorblock::Pack::with_mode`]).
    sponsorblock: RwLock<(Option<sponsorblock::Pack>, sponsorblock::Mode)>,
}

/// The recipes switched on, compiled (docs/specs/recipes.md).
#[derive(Default)]
struct Recipes {
    /// Their blocking and cosmetic rules, each restricted to its site.
    engine: adblock::Engine,
    /// Their exceptions (`@@`), as blocking rules: what one of them matches goes through,
    /// whatever the lists say. (`adblock` looks at an engine's exceptions only once one of its
    /// own blocking rules matched, so the recipes' could not except the lists' rules.)
    allow: adblock::Engine,
    steps: Vec<SiteSteps>,
    /// Their JSON paths to prune: site, URL pattern, paths.
    prune: Vec<(String, String, Vec<String>)>,
    /// Their probes for the verifier, by site.
    probes: Vec<(String, renegade_recipes::Probe)>,
    /// Their player guards, by site.
    guards: Vec<(String, renegade_recipes::Guard)>,
    /// Their documents loaded at their address as asked (URL patterns).
    asked: Vec<String>,
}

/// Layer 2's rules for a frame (see [`Shield::cosmetic`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cosmetic {
    /// CSS selectors of elements to hide: the site's own and the generic ones that need no
    /// class or id.
    pub hide: Vec<String>,
    /// The site's procedural rules (`:has-text()`, `:upward()`…) and rules with an action
    /// (`:remove()`, `:style()`…), as `adblock` gives them:
    /// `{ "selector": [{ "type", "arg" }…], "action"?: { "type", "arg"? } }`.
    pub procedural: Vec<serde_json::Value>,
    /// Whether generic rules apply (no `$generichide` exception): those the frame's classes and
    /// ids call for, and the heuristics.
    pub generic: bool,
}

impl Shield {
    pub fn new(engine: adblock::Engine, paused: impl IntoIterator<Item = String>) -> Self {
        Self {
            engine: RwLock::new(engine),
            paused: RwLock::new(paused.into_iter().collect()),
            paused_pages: RwLock::default(),
            kept: RwLock::default(),
            stand_ins: RwLock::default(),
            integrity: RwLock::default(),
            params: RwLock::default(),
            unwraps: RwLock::default(),
            heuristics: RwLock::default(),
            consent: RwLock::default(),
            recipes: RwLock::default(),
            scriptlets: RwLock::default(),
            page_rules: RwLock::default(),
            html: RwLock::default(),
            walls: RwLock::default(),
            owners: RwLock::default(),
            sponsored: RwLock::default(),
            sponsorblock: RwLock::default(),
        }
    }

    /// Station 2: what to do with `request`. Takes microseconds; called on the IO thread.
    ///
    /// Blocked (or answered with a stand-in) as the lists say, a page itself never; otherwise
    /// sent, with changes where tracking protection has some: a redirect tracker's destination
    /// instead of the tracker, the address without its tracking parameters, the referrer cut to
    /// its origin on the way to another site, and `Sec-GPC: 1` with every page and frame.
    pub fn check(&self, request: &Request) -> Verdict {
        if !is_http(&request.url) {
            return Verdict::Allow;
        }
        let document = matches!(
            request.kind,
            ResourceKind::MainFrame | ResourceKind::SubFrame
        );
        // A worker has no tab: the origin it runs for stands for the page.
        let page = match request.page.is_empty() {
            true => &request.source,
            false => &request.page,
        };
        // A page itself is first party wherever it goes; anything else on another site than the
        // page's is third party.
        let third_party =
            request.kind != ResourceKind::MainFrame && site(&request.url) != site(page);
        // Where Shield is paused, and for the integrity list: GPC (a legal opt-out, not a
        // block) and cookies, third-party ones too (the way back from blocking them), nothing
        // else.
        let only_gpc = || match third_party {
            true => Verdict::Rewrite(Rewrite {
                gpc: document,
                cookies: true,
                ..Rewrite::default()
            }),
            false => rewrite(None, None, document, true, false, false),
        };
        if self.is_paused_on(page) {
            return only_gpc();
        }
        let Some(asked) = asked(request) else {
            return only_gpc();
        };
        {
            let integrity = self
                .integrity
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            // Its rules name no type, which `adblock` never matches to a page itself: a page is
            // asked about as a frame.
            let as_frame = Request {
                kind: ResourceKind::SubFrame,
                ..request.clone()
            };
            let as_frame = match request.kind {
                ResourceKind::MainFrame => crate::asked(&as_frame),
                _ => None,
            };
            let protected = as_frame.as_ref().unwrap_or(&asked);
            if integrity.check_network_request(protected).should_block() {
                return only_gpc();
            }
        }
        let referrer = tracking::trimmed_referrer(&request.referrer, &request.url);
        // A document the verifier found broken without Shield's changes to its address, this
        // run or (a recipe's `asked`) for good.
        let kept = document
            && (self
                .kept
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&request.url)
                || self
                    .recipes
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .asked
                    .iter()
                    .any(|pattern| url_matches(&request.url, pattern)));
        if document && !kept {
            let unwraps = self.unwraps.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(destination) = tracking::unwrap(&unwraps, &request.url) {
                return rewrite(
                    Some(destination),
                    referrer,
                    true,
                    !third_party,
                    false,
                    false,
                );
            }
        }
        // The site's recipes first: what they block is blocked and what they except goes
        // through, whatever the lists say.
        let recipes = self.recipes.read().unwrap_or_else(PoisonError::into_inner);
        let by_recipe = recipes.engine.check_network_request(&asked);
        let excepted =
            !by_recipe.should_block() && recipes.allow.check_network_request(&asked).should_block();
        drop(recipes);
        let result = match by_recipe.should_block() || excepted {
            true => by_recipe,
            false => {
                let engine = self.engine.read().unwrap_or_else(PoisonError::into_inner);
                engine.check_network_request(&asked)
            }
        };
        // A page itself is never blocked: that needs a "blocked page" with a way through
        // (rule 7), which does not exist yet, so `$document` rules wait for it.
        if request.kind != ResourceKind::MainFrame && result.should_block() {
            // ponytail: the stand-in is decoded for each request (most are a few bytes); cache
            // them by name if a profile ever shows it.
            return match result.redirect.as_deref().and_then(stand_in) {
                Some(stand_in) => Verdict::Redirect(stand_in),
                None => Verdict::Block,
            };
        }
        // A heuristic: `navigator.sendBeacon` to another site is analytics (`<a ping>` sends
        // nothing at all: the engine's preference).
        if request.kind == ResourceKind::Ping && site(&request.url) != site(page) {
            return Verdict::Block;
        }
        // A `redirect-rule` alone answers nothing: it only says how to block. Then the pack's
        // parameters, on what the lists left.
        let listed = result.rewritten_url;
        let cleaned = {
            let params = self.params.read().unwrap_or_else(PoisonError::into_inner);
            let url = listed.as_deref().unwrap_or(&request.url);
            let kind = type_name(request.kind);
            let again = adblock::request::Request::new(url, &request.source, kind, &request.method);
            again
                .ok()
                .and_then(|again| params.check_network_request(&again).rewritten_url)
        };
        // Station 5: a body a rule names is filtered once it is complete.
        let filter = self.filters_body(request, page);
        // The 1×1 image heuristic: what came back is judged ([`pixel`]).
        let measure = tracking::may_be_pixel(request, third_party);
        rewrite(
            cleaned.or(listed).filter(|_| !kept),
            referrer,
            document,
            !third_party,
            filter,
            measure,
        )
    }

    /// The `shield-core` pack's tracking parameters, in the filter syntax (`$removeparam=…`).
    /// The `shield-core` pack's sponsored content rules, in the filter syntax (cosmetic).
    pub fn set_sponsored(&self, rules: &str) {
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(rules.to_owned(), Default::default());
        let sponsored = adblock::Engine::new_with_filter_set(set);
        *self
            .sponsored
            .write()
            .unwrap_or_else(PoisonError::into_inner) = sponsored;
    }

    pub fn set_params(&self, rules: &str) {
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(rules.to_owned(), Default::default());
        let params = adblock::Engine::new_with_filter_set(set);
        *self.params.write().unwrap_or_else(PoisonError::into_inner) = params;
    }

    /// The `shield-core` pack's redirect trackers (see [`unwraps`]).
    pub fn set_unwraps(&self, unwraps: Vec<Unwrap>) {
        *self.unwraps.write().unwrap_or_else(PoisonError::into_inner) = unwraps;
    }

    /// The filter rules that decide about `request`: a blocking rule that matches it, then an
    /// exception that overrides it, each with the list it came from (its index, in the order
    /// the lists were added). Only an engine compiled with debug information and without
    /// optimizing (`FilterSet::new(true)`, `Engine::new_with_filter_set_no_optimize`) knows
    /// them: the fixture tool's, never the browser's.
    pub fn rules_matched(&self, request: &Request) -> Vec<(String, Option<usize>)> {
        let Some(asked) = asked(request).filter(|_| request.kind != ResourceKind::MainFrame) else {
            return Vec::new();
        };
        let engine = self.engine.read().unwrap_or_else(PoisonError::into_inner);
        let result = engine.check_network_request(&asked);
        [result.filter, result.exception]
            .into_iter()
            .flatten()
            .filter_map(|rule| {
                let list = rule.source_location.map(|at| at.source_index as usize);
                Some((rule.raw_line?, list))
            })
            .collect()
    }

    /// Replaces the filter engine, for example with one compiled from fresh lists. It gets the
    /// stand-ins.
    pub fn set_engine(&self, mut engine: adblock::Engine) {
        // Locks in the order `set_stand_ins` takes them: stand-ins set meanwhile are not lost.
        let stand_ins = self
            .stand_ins
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        engine.use_resources(stand_ins.iter().cloned());
        let old = std::mem::replace(
            &mut *self.engine.write().unwrap_or_else(PoisonError::into_inner),
            engine,
        );
        drop(stand_ins);
        // Dropped outside the locks: freeing a big engine takes a while.
        drop(old);
    }

    /// The stand-ins `$redirect` rules may name (see [`stand_ins`]), from now on.
    pub fn set_stand_ins(&self, stand_ins: Vec<Resource>) {
        let mut stored = self
            .stand_ins
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let mut engine = self.engine.write().unwrap_or_else(PoisonError::into_inner);
        engine.use_resources(stand_ins.iter().cloned());
        let mut recipes = self.recipes.write().unwrap_or_else(PoisonError::into_inner);
        recipes.engine.use_resources(stand_ins.iter().cloned());
        *stored = stand_ins;
    }

    /// The recipes switched on, compiled, from now on: their rules for the requests to come,
    /// their steps for the frames that start.
    pub fn set_recipes(&self, compiled: &Compiled) {
        let engine = |rules: Vec<&str>| {
            let mut set = adblock::lists::FilterSet::new(false);
            set.add_filter_list(rules.join("\n"), Default::default());
            adblock::Engine::new_with_filter_set(set)
        };
        let (allow, rules): (Vec<&str>, Vec<&str>) = compiled
            .filters
            .lines()
            .partition(|rule| rule.starts_with("@@"));
        let allow = engine(allow.iter().map(|rule| &rule[2..]).collect());
        let mut rules = engine(rules);
        // Locks in the order `set_stand_ins` takes them.
        let stand_ins = self
            .stand_ins
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        rules.use_resources(stand_ins.iter().cloned());
        let prune = compiled.prune.iter().flat_map(|(site, prunes)| {
            prunes
                .iter()
                .map(|p| (site.clone(), p.url.clone(), p.paths.clone()))
        });
        let recipes = Recipes {
            engine: rules,
            allow,
            steps: compiled.steps.clone(),
            prune: prune.collect(),
            probes: compiled
                .probes
                .iter()
                .flat_map(|(site, probes)| probes.iter().map(|p| (site.clone(), p.clone())))
                .collect(),
            guards: compiled.guards.clone().into_iter().collect(),
            asked: compiled.asked.clone(),
        };
        *self.recipes.write().unwrap_or_else(PoisonError::into_inner) = recipes;
        drop(stand_ins);
        let scriptlets = scriptlets::rules_in(&compiled.filters);
        self.set_recipe_scriptlets(scriptlets.collect::<Vec<_>>().join("\n"));
    }

    /// SponsorBlock's pack (the `shield-core` pack's `sponsorblock.json`). Frames take it from
    /// their next document on.
    pub fn set_sponsorblock(&self, pack: sponsorblock::Pack) {
        let mut kept = self
            .sponsorblock
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        kept.0 = Some(pack);
    }

    /// The user's choice for SponsorBlock (Settings › Shield). Frames take it from their next
    /// document on.
    pub fn set_sponsor_mode(&self, mode: sponsorblock::Mode) {
        let mut kept = self
            .sponsorblock
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        kept.1 = mode;
    }

    /// SponsorBlock's pack as the user's choice leaves it, if it is on and knows the videos of a
    /// frame showing `url`.
    pub fn sponsorblock(&self, url: &str) -> Option<Arc<sponsorblock::Pack>> {
        let kept = self
            .sponsorblock
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let (pack, mode) = (kept.0.as_ref()?, kept.1);
        pack.covers(url)
            .then(|| pack.with_mode(mode))
            .flatten()
            .map(Arc::new)
    }

    /// The player guard of the recipes for a frame showing `url` (its site's), or null.
    pub fn guard(&self, url: &str) -> serde_json::Value {
        let site = site(url);
        let recipes = self.recipes.read().unwrap_or_else(PoisonError::into_inner);
        let guard = recipes
            .guards
            .iter()
            .find(|(s, _)| Some(s) == site.as_ref());
        guard
            .and_then(|(_, guard)| serde_json::to_value(guard).ok())
            .unwrap_or_default()
    }

    /// The recipes' probes for a page at `url` (its site's), for the verifier: `[{ "expect",
    /// "sel", "chars"? }]`.
    pub fn probes(&self, url: &str) -> serde_json::Value {
        let site = site(url);
        let recipes = self.recipes.read().unwrap_or_else(PoisonError::into_inner);
        let probes = recipes
            .probes
            .iter()
            .filter(|(s, _)| Some(s) == site.as_ref());
        let probes: Vec<&renegade_recipes::Probe> = probes.map(|(_, p)| p).collect();
        serde_json::to_value(probes).unwrap_or_default()
    }

    /// The recipes' page actions for a frame showing `url`: those of its site whose patterns
    /// match it, in merge order, as `[{ "id", "site", "steps" }]`.
    pub fn steps(&self, url: &str) -> serde_json::Value {
        let Some(site) = site(url) else {
            return serde_json::Value::Array(Vec::new());
        };
        let recipes = self.recipes.read().unwrap_or_else(PoisonError::into_inner);
        let steps: Vec<&SiteSteps> = recipes
            .steps
            .iter()
            .filter(|s| s.site == site)
            .filter(|s| s.matches.is_empty() || s.matches.iter().any(|m| url_matches(url, m)))
            .collect();
        serde_json::to_value(steps).unwrap_or_default()
    }

    /// The integrity allowlist, in the filter syntax: a request any of its rules matches is
    /// never blocked, whatever the lists say.
    pub fn set_integrity(&self, rules: &str) {
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(rules.to_owned(), Default::default());
        let integrity = adblock::Engine::new_with_filter_set(set);
        *self
            .integrity
            .write()
            .unwrap_or_else(PoisonError::into_inner) = integrity;
    }

    /// Layer 2: the cosmetic rules for a frame showing `url`.
    pub fn cosmetic(&self, url: &str) -> Cosmetic {
        let engine = self.engine.read().unwrap_or_else(PoisonError::into_inner);
        let found = engine.url_cosmetic_resources(url);
        drop(engine);
        let recipes = self.recipes.read().unwrap_or_else(PoisonError::into_inner);
        let own = recipes.engine.url_cosmetic_resources(url);
        drop(recipes);
        let sponsored = self
            .sponsored
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let sponsored = sponsored.url_cosmetic_resources(url);
        // A recipe's `#@#` takes a list's rule, or a sponsored one, off its site.
        let listed = found
            .hide_selectors
            .into_iter()
            .chain(sponsored.hide_selectors);
        let listed = listed.filter(|selector| !own.exceptions.contains(selector));
        let mut hide: Vec<String> = listed.chain(own.hide_selectors).collect();
        hide.sort_unstable();
        hide.dedup();
        let procedural = found.procedural_actions.into_iter();
        let procedural = procedural.chain(sponsored.procedural_actions);
        let mut procedural: Vec<String> = procedural.chain(own.procedural_actions).collect();
        procedural.sort_unstable();
        Cosmetic {
            hide,
            procedural: procedural
                .iter()
                .filter_map(|rule| serde_json::from_str(rule).ok())
                .collect(),
            generic: !found.generichide,
        }
    }

    /// Layer 2: the generic cosmetic rules the `classes` and `ids` of a frame showing `url`
    /// call for, less the site's exceptions.
    pub fn hide_generic(&self, url: &str, classes: &[&str], ids: &[&str]) -> Vec<String> {
        let engine = self.engine.read().unwrap_or_else(PoisonError::into_inner);
        // ponytail: the site's exceptions are looked up again for every message (about 0.1 ms);
        // keep them per frame if a profile shows it.
        let mut exceptions = engine.url_cosmetic_resources(url).exceptions;
        let recipes = self.recipes.read().unwrap_or_else(PoisonError::into_inner);
        exceptions.extend(recipes.engine.url_cosmetic_resources(url).exceptions);
        drop(recipes);
        engine.hidden_class_id_selectors(classes, ids, &exceptions)
    }

    /// Layer 2's list-free heuristics, as [`agent::heuristics`] checked them.
    pub fn heuristics(&self) -> serde_json::Value {
        let heuristics = self
            .heuristics
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        heuristics.clone()
    }

    /// Sets them, for the tabs opened from now on.
    pub fn set_heuristics(&self, heuristics: serde_json::Value) {
        *self
            .heuristics
            .write()
            .unwrap_or_else(PoisonError::into_inner) = heuristics;
    }

    /// The sites each owner serves its own code from, as [`reinsert::owners`] checked them.
    pub fn owners(&self) -> reinsert::Owners {
        self.owners
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set_owners(&self, owners: reinsert::Owners) {
        *self.owners.write().unwrap_or_else(PoisonError::into_inner) = owners;
    }

    /// Cookie Monster's tables, as [`consent::tables`] made them.
    pub fn consent(&self) -> serde_json::Value {
        let consent = self.consent.read().unwrap_or_else(PoisonError::into_inner);
        consent.clone()
    }

    /// Sets them, for the tabs opened from now on.
    pub fn set_consent(&self, tables: serde_json::Value) {
        *self.consent.write().unwrap_or_else(PoisonError::into_inner) = tables;
    }

    /// Whether Shield is paused on the page at `url`: on its site, or on the page itself.
    pub fn is_paused_on(&self, url: &str) -> bool {
        {
            let paused = self.paused.read().unwrap_or_else(PoisonError::into_inner);
            if !paused.is_empty() && site(url).is_some_and(|site| paused.contains(&site)) {
                return true;
            }
        }
        let pages = self
            .paused_pages
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        !pages.is_empty() && pages.contains(page_key(url))
    }

    pub fn is_page_paused(&self, url: &str) -> bool {
        let pages = self
            .paused_pages
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        pages.contains(page_key(url))
    }

    /// Loads the document at `url` as asked from now on, until Renegade closes: without the
    /// parameters Shield would take off, nor skipping a redirect tracker. The verifier's step
    /// for a page that came back with an error once Shield had changed its address.
    /// ponytail: for this run; a recipe field to keep it is a change of the recipe vocabulary.
    pub fn keep_address(&self, url: &str) {
        let mut kept = self.kept.write().unwrap_or_else(PoisonError::into_inner);
        kept.insert(url.to_owned());
    }

    /// Pauses Shield on the page at `url`, or resumes it, until Renegade closes.
    pub fn set_page_paused(&self, url: &str, paused: bool) {
        let mut pages = self
            .paused_pages
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        match paused {
            true => pages.insert(page_key(url).to_owned()),
            false => pages.remove(page_key(url)),
        };
    }

    pub fn is_paused(&self, site: &str) -> bool {
        let paused = self.paused.read().unwrap_or_else(PoisonError::into_inner);
        paused.contains(site)
    }

    pub fn set_paused(&self, site: &str, paused: bool) {
        let mut sites = self.paused.write().unwrap_or_else(PoisonError::into_inner);
        match paused {
            true => sites.insert(site.to_owned()),
            false => sites.remove(site),
        };
    }
}

/// The site of an `http` or `https` URL: its registrable domain (`news.example.co.uk` →
/// `example.co.uk`), or the host itself for an address or a name with no public suffix.
pub fn site(url: &str) -> Option<String> {
    if !is_http(url) {
        return None;
    }
    let parsed = adblock::url_parser::parse_url(url)?;
    let site = match parsed.domain() {
        "" => parsed.hostname(),
        domain => domain,
    };
    (!site.is_empty()).then(|| site.to_owned())
}

/// The host of an `http` or `https` URL.
pub fn host(url: &str) -> Option<String> {
    if !is_http(url) {
        return None;
    }
    let parsed = adblock::url_parser::parse_url(url)?;
    Some(parsed.hostname().to_owned()).filter(|host| !host.is_empty())
}

/// A page as pausing knows it: its URL without the fragment.
fn page_key(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

fn is_http(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn asked(request: &Request) -> Option<adblock::request::Request> {
    let kind = type_name(request.kind);
    adblock::request::Request::new(&request.url, &request.source, kind, &request.method).ok()
}

/// A request's type in the filter syntax (`$script`, `$image`…), as `adblock` spells it.
pub fn type_name(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::MainFrame => "main_frame",
        ResourceKind::SubFrame => "sub_frame",
        ResourceKind::Stylesheet => "stylesheet",
        ResourceKind::Script | ResourceKind::SharedWorker => "script",
        ResourceKind::Image => "image",
        ResourceKind::Font => "font",
        ResourceKind::Media => "media",
        ResourceKind::Xhr => "xmlhttprequest",
        ResourceKind::Ping => "ping",
        ResourceKind::Object => "object",
        ResourceKind::Other => "other",
    }
}

/// The type [`type_name`] spells `name`.
pub fn kind_named(name: &str) -> Option<ResourceKind> {
    use ResourceKind::*;
    [
        MainFrame, SubFrame, Stylesheet, Script, Image, Font, Media, Xhr, Ping, Object, Other,
    ]
    .into_iter()
    .find(|&kind| type_name(kind) == name)
}

/// `allow`, `block`, `redirect` or `rewrite` (sent to a cleaner address), as reports and
/// fixtures write a verdict. A request sent with only its referrer trimmed or `Sec-GPC` added
/// is `allow`.
pub fn verdict_name(verdict: &Verdict) -> &'static str {
    match verdict {
        Verdict::Allow => "allow",
        Verdict::Block => "block",
        Verdict::Redirect(_) => "redirect",
        Verdict::Rewrite(Rewrite { url: Some(_), .. }) => "rewrite",
        Verdict::Rewrite(_) => "allow",
    }
}

/// A rewrite, or a plain `allow` where nothing changes. (Its cookies matter only to a request
/// that has changes: the engine decides about the others.)
fn rewrite(
    url: Option<String>,
    referrer: Option<String>,
    gpc: bool,
    cookies: bool,
    filter_body: bool,
    measure: bool,
) -> Verdict {
    match url.is_some() || referrer.is_some() || gpc || filter_body || measure {
        true => Verdict::Rewrite(Rewrite {
            url,
            referrer,
            gpc,
            cookies,
            filter_body,
            measure,
        }),
        false => Verdict::Allow,
    }
}

/// The stand-ins in a `shield-core` pack's `stand-ins.json`: `adblock` resources, their
/// content in base64.
pub fn stand_ins(json: &str) -> Result<Vec<Resource>, Error> {
    let pack: serde_json::Value =
        serde_json::from_str(json).map_err(|_| Error::Pack("stand-ins.json is not JSON"))?;
    serde_json::from_value(pack["resources"].clone())
        .map_err(|_| Error::Pack("stand-ins.json: unreadable resources"))
}

/// The stand-in in the `data:` URL `adblock` gives for a redirect (`data:<type>;base64,<body>`).
fn stand_in(data_url: &str) -> Option<StandIn> {
    let (mime, body) = data_url.strip_prefix("data:")?.split_once(";base64,")?;
    let body = BASE64_STANDARD.decode(body).ok()?;
    Some(StandIn {
        mime: mime.to_owned(),
        body: body.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use renegade_engine::ViewId;

    fn engine(rules: &str) -> adblock::Engine {
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(rules.to_owned(), Default::default());
        adblock::Engine::new_with_filter_set(set)
    }

    fn request(url: &str, page: &str, kind: ResourceKind) -> Request {
        Request {
            view: Some(ViewId(2)),
            url: url.into(),
            method: "GET".into(),
            source: page.into(),
            page: page.into(),
            kind,
            identity: String::new(),
            referrer: String::new(),
        }
    }

    const PAGE: &str = "https://news.example/article/1";

    #[test]
    fn blocks_what_the_rules_say_and_keeps_their_exceptions() {
        let shield = Shield::new(
            engine(
                "||ads.example^\n\
                 @@||ads.example/consent.js^\n\
                 ||tracker.example^$third-party\n\
                 ||beacon.example^$important\n\
                 @@||beacon.example^\n\
                 ||video-ads.example^$script",
            ),
            [],
        );
        let verdict = |url: &str, kind| shield.check(&request(url, PAGE, kind));
        use ResourceKind::*;
        assert_eq!(
            verdict("https://ads.example/banner.js", Script),
            Verdict::Block
        );
        assert_eq!(
            verdict("https://cdn.ads.example/x.gif", Image),
            Verdict::Block
        );
        assert_eq!(
            verdict("https://ads.example/frame", SubFrame),
            Verdict::Block
        );
        assert_eq!(
            verdict("https://ads.example/consent.js", Script),
            Verdict::Allow
        );
        assert_eq!(
            verdict("https://news.example/app.js", Script),
            Verdict::Allow
        );
        assert_eq!(
            verdict("https://tracker.example/t.js", Script),
            Verdict::Block
        );
        // `$important` beats an exception.
        assert_eq!(verdict("https://beacon.example/b", Ping), Verdict::Block);
        // `$script` only.
        assert_eq!(
            verdict("https://video-ads.example/a.js", Script),
            Verdict::Block
        );
        assert_eq!(
            verdict("https://video-ads.example/a.mp4", Media),
            Verdict::Allow
        );
        // First party: `$third-party` does not apply.
        let own = Request {
            source: "https://tracker.example/".into(),
            page: "https://tracker.example/".into(),
            ..request("https://tracker.example/t.js", "", Script)
        };
        assert_eq!(shield.check(&own), Verdict::Allow);
    }

    #[test]
    fn an_ad_server_named_by_address_is_blocked_and_rules_needing_a_lookup_are_dropped() {
        // The lists name some ad servers by address, which matches a request to that address.
        // uBlock Origin's `$ipaddress=` rules need the address a name resolves to: `adblock`
        // drops them whole, so none applies without its address (shield.md, IP lists).
        let shield = Shield::new(
            engine(
                "||192.0.2.7^\n\
                 *$script,ipaddress=198.51.100.9\n\
                 ||ads.example^$script,ipaddress=/^203\\.0\\.113\\./",
            ),
            [],
        );
        let verdict = |url: &str| shield.check(&request(url, PAGE, ResourceKind::Script));
        assert_eq!(verdict("http://192.0.2.7/ad.js"), Verdict::Block);
        assert_eq!(verdict("https://192.0.2.7:8443/ad.js"), Verdict::Block);
        assert_eq!(verdict("http://192.0.2.8/ad.js"), Verdict::Allow);
        for url in [
            "https://cdn.example/app.js",
            "http://198.51.100.9/app.js",
            "https://ads.example/a.js",
        ] {
            assert_eq!(verdict(url), Verdict::Allow, "{url}");
        }
    }

    #[test]
    fn an_extensions_own_requests_are_checked_like_a_pages() {
        // An extension's service worker has no tab: its origin stands for the page (spec
        // extensions.md, order of authority).
        let shield = Shield::new(engine("||ads.example^\n||tracker.example^$third-party"), []);
        let origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
        for url in ["https://ads.example/a.js", "https://tracker.example/t.gif"] {
            let worker = Request {
                view: None,
                page: String::new(),
                ..request(url, origin, ResourceKind::Xhr)
            };
            assert_eq!(shield.check(&worker), Verdict::Block, "{url}");
        }
    }

    #[test]
    fn a_page_itself_and_other_schemes_are_never_blocked() {
        let shield = Shield::new(engine("||ads.example^\n/banner"), []);
        let page = request("https://ads.example/", "", ResourceKind::MainFrame);
        // Loaded, with nothing changed but Global Privacy Control.
        assert_eq!(shield.check(&page), gpc_only());
        for url in [
            "data:image/gif;base64,R0lGOD/banner",
            "blob:https://news.example/banner",
        ] {
            let other = request(url, PAGE, ResourceKind::Image);
            assert_eq!(shield.check(&other), Verdict::Allow, "{url}");
        }
    }

    fn gpc_only() -> Verdict {
        Verdict::Rewrite(Rewrite {
            gpc: true,
            cookies: true,
            ..Rewrite::default()
        })
    }

    fn tracking_shield() -> Shield {
        let shield = Shield::new(
            engine(
                "$removeparam=fbclid\n\
                 ||shop.example^$removeparam=ref\n\
                 ||ads.example^",
            ),
            [],
        );
        shield.set_params(include_str!("../../../packs/shield-core/params.txt"));
        let unwraps = unwraps(include_str!("../../../packs/shield-core/unwrap.json"));
        shield.set_unwraps(unwraps.unwrap());
        shield
    }

    #[test]
    fn a_document_the_verifier_keeps_is_loaded_as_asked() {
        let shield = tracking_shield();
        let page = "https://shop.example/item?id=3&utm_source=news";
        let url = |at: &str, kind| match shield.check(&request(at, PAGE, kind)) {
            Verdict::Rewrite(rewrite) => rewrite.url,
            _ => None,
        };
        let cleaned = Some("https://shop.example/item?id=3".to_owned());
        assert_eq!(url(page, ResourceKind::MainFrame), cleaned);
        shield.keep_address(page);
        assert_eq!(url(page, ResourceKind::MainFrame), None);
        // Only the document: the same address asked for by a script is still cleaned.
        assert_eq!(url(page, ResourceKind::Xhr), cleaned);
        // A redirect tracker kept is not skipped.
        let wrapped = "https://www.google.com/url?q=https%3A%2F%2Fnews.example%2F&sa=D";
        assert!(url(wrapped, ResourceKind::MainFrame).is_some());
        shield.keep_address(wrapped);
        assert_eq!(url(wrapped, ResourceKind::MainFrame), None);
        // For good, by a recipe's `asked`: the place, with any query; other places are cleaned.
        let shield = tracking_shield();
        let url = |at: &str, kind| match shield.check(&request(at, PAGE, kind)) {
            Verdict::Rewrite(rewrite) => rewrite.url,
            _ => None,
        };
        shield.set_recipes(&Compiled {
            asked: vec!["*://shop.example/item?*".into()],
            ..Compiled::default()
        });
        assert_eq!(url(page, ResourceKind::MainFrame), None);
        let other = "https://shop.example/item?id=4&utm_medium=mail";
        assert_eq!(url(other, ResourceKind::SubFrame), None);
        assert_eq!(url(page, ResourceKind::Xhr), cleaned);
        assert!(
            url(
                "https://shop.example/list?utm_source=news",
                ResourceKind::MainFrame
            )
            .is_some()
        );
    }

    #[test]
    fn tracking_parameters_are_taken_off_pages_and_requests() {
        let shield = tracking_shield();
        let cleaned = |url: &str, kind| match shield.check(&request(url, PAGE, kind)) {
            Verdict::Rewrite(rewrite) => rewrite.url,
            _ => None,
        };
        use ResourceKind::*;
        // The lists' click ids and the pack's campaign tags, on the page itself too.
        assert_eq!(
            cleaned(
                "https://shop.example/item?id=3&utm_source=news&fbclid=x&ref=home",
                MainFrame
            ),
            Some("https://shop.example/item?id=3".into())
        );
        assert_eq!(
            cleaned("https://api.example/v1?q=1&utm_medium=email", Xhr),
            Some("https://api.example/v1?q=1".into())
        );
        // A site's own parameter goes only where its rule says.
        assert_eq!(cleaned("https://news.example/?ref=home", MainFrame), None);
        assert_eq!(
            cleaned("https://shop.example/item?id=3#utm_source=x", MainFrame),
            None
        );
        assert_eq!(
            verdict_name(&shield.check(&request(
                "https://shop.example/?utm_campaign=x",
                PAGE,
                MainFrame
            ))),
            "rewrite"
        );
    }

    #[test]
    fn a_redirect_tracker_is_skipped_by_pages_and_frames_only() {
        let shield = tracking_shield();
        let wrapped =
            "https://www.google.com/url?q=https%3A%2F%2Fnews.example%2Fa%3Futm_source%3Dg&sa=D";
        let Verdict::Rewrite(rewrite) =
            shield.check(&request(wrapped, PAGE, ResourceKind::MainFrame))
        else {
            panic!("not rewritten")
        };
        // Straight to the destination; its own parameters go when that request is checked.
        assert_eq!(
            rewrite.url.as_deref(),
            Some("https://news.example/a?utm_source=g")
        );
        assert!(rewrite.gpc);
        assert_eq!(
            shield.check(&request(wrapped, PAGE, ResourceKind::Xhr)),
            Verdict::Allow
        );
    }

    #[test]
    fn a_referrer_leaving_for_another_site_is_cut_to_its_origin() {
        let shield = tracking_shield();
        let leaking = |url: &str, kind| {
            shield.check(&Request {
                referrer: "https://news.example/2026/secret-story?id=7".into(),
                ..request(url, PAGE, kind)
            })
        };
        assert_eq!(
            leaking("https://cdn.other.example/lib.js", ResourceKind::Script),
            Verdict::Rewrite(Rewrite {
                referrer: Some("https://news.example/".into()),
                ..Rewrite::default()
            })
        );
        // Within the site it may go, as the page's policy says.
        assert_eq!(
            leaking("https://static.news.example/a.js", ResourceKind::Script),
            Verdict::Allow
        );
        // A frame of another site: origin only, and GPC.
        assert_eq!(
            leaking("https://video.example/embed", ResourceKind::SubFrame),
            Verdict::Rewrite(Rewrite {
                referrer: Some("https://news.example/".into()),
                gpc: true,
                ..Rewrite::default()
            })
        );
    }

    #[test]
    fn cookies_go_only_to_the_pages_own_site_unless_shield_is_paused_there() {
        let shield = tracking_shield();
        let cookies = |url: &str, kind| match shield.check(&request(url, PAGE, kind)) {
            Verdict::Rewrite(rewrite) => rewrite.cookies,
            other => panic!("{url}: {other:?}"),
        };
        use ResourceKind::*;
        assert!(!cookies("https://video.example/embed", SubFrame));
        assert!(cookies("https://comments.news.example/embed", SubFrame));
        // A page is first party wherever it goes, whatever page came before it.
        assert!(cookies("https://shop.example/?fbclid=1", MainFrame));
        assert!(!cookies("https://api.example/v1?fbclid=1", Xhr));
        // Paused: a request to another site gets a rewrite only for its cookies to go.
        shield.set_paused("news.example", true);
        assert!(cookies("https://video.example/embed", SubFrame));
        assert_eq!(
            shield.check(&request("https://cdn.example/lib.js", PAGE, Script)),
            Verdict::Rewrite(Rewrite {
                cookies: true,
                ..Rewrite::default()
            })
        );
        assert_eq!(
            shield.check(&request("https://static.news.example/a.js", PAGE, Script)),
            Verdict::Allow
        );
    }

    #[test]
    fn a_beacon_to_another_site_is_blocked() {
        let shield = tracking_shield();
        let beacon = |url: &str| shield.check(&request(url, PAGE, ResourceKind::Ping));
        assert_eq!(beacon("https://collect.example/b"), Verdict::Block);
        assert_eq!(beacon("https://stats.news.example/b"), Verdict::Allow);
    }

    #[test]
    fn paused_or_on_the_integrity_list_a_request_changes_only_by_gpc() {
        let shield = tracking_shield();
        shield.set_integrity("||pay.example/checkout/");
        let page = request(
            "https://pay.example/checkout/?utm_source=x",
            PAGE,
            ResourceKind::MainFrame,
        );
        assert_eq!(shield.check(&page), gpc_only());
        shield.set_paused("news.example", true);
        let decorated = request(
            "https://shop.example/?fbclid=1",
            PAGE,
            ResourceKind::SubFrame,
        );
        assert_eq!(shield.check(&decorated), gpc_only());
        let script = request(
            "https://ads.example/a.js?fbclid=1",
            PAGE,
            ResourceKind::Script,
        );
        assert_eq!(
            shield.check(&script),
            Verdict::Rewrite(Rewrite {
                cookies: true,
                ..Rewrite::default()
            })
        );
    }

    #[test]
    fn pausing_a_site_lets_everything_on_its_pages_through() {
        let shield = Shield::new(engine("||ads.example^"), ["example.co.uk".to_owned()]);
        // Let through: with its cookies, the way back from blocking them.
        let on = |page: &str| {
            let verdict = shield.check(&request(
                "https://ads.example/a.js",
                page,
                ResourceKind::Script,
            ));
            match verdict {
                Verdict::Rewrite(Rewrite { cookies: true, .. }) => Verdict::Allow,
                other => other,
            }
        };
        // Any page of the paused site, whatever the subdomain; another site is still covered.
        assert_eq!(on("https://www.example.co.uk/"), Verdict::Allow);
        assert_eq!(on("https://shop.example.co.uk/basket"), Verdict::Allow);
        assert_eq!(on("https://other.co.uk/"), Verdict::Block);
        shield.set_paused("example.co.uk", false);
        shield.set_paused("other.co.uk", true);
        assert_eq!(on("https://www.example.co.uk/"), Verdict::Block);
        assert_eq!(on("https://other.co.uk/"), Verdict::Allow);
        assert!(shield.is_paused("other.co.uk") && !shield.is_paused("example.co.uk"));
    }

    #[test]
    fn a_worker_is_judged_by_the_origin_it_runs_for() {
        let shield = Shield::new(
            engine("||ads.example^$third-party"),
            ["news.example".into()],
        );
        let worker = |source: &str| Request {
            view: None,
            page: String::new(),
            source: source.into(),
            ..request("https://ads.example/a.js", "", ResourceKind::Other)
        };
        // Paused: the worker's origin is the paused site.
        assert_eq!(
            verdict_name(&shield.check(&worker("https://news.example"))),
            "allow"
        );
        assert_eq!(
            shield.check(&worker("https://blog.example")),
            Verdict::Block
        );
    }

    #[test]
    fn a_new_engine_takes_over() {
        let shield = Shield::new(engine(""), []);
        let ad = request("https://ads.example/a.js", PAGE, ResourceKind::Script);
        assert_eq!(shield.check(&ad), Verdict::Allow);
        shield.set_engine(engine("||ads.example^"));
        assert_eq!(shield.check(&ad), Verdict::Block);
    }

    #[test]
    fn sites_are_registrable_domains() {
        assert_eq!(
            site("https://www.news.example.co.uk/a?b").as_deref(),
            Some("example.co.uk")
        );
        assert_eq!(
            site("http://example.com:8080/").as_deref(),
            Some("example.com")
        );
        assert_eq!(site("http://127.0.0.1:9/").as_deref(), Some("127.0.0.1"));
        assert_eq!(site("http://localhost/").as_deref(), Some("localhost"));
        assert_eq!(site("renegade://newtab/"), None);
        assert_eq!(site("about:blank"), None);
    }

    /// Every recorded page in `tests/fixtures/shield/`: each request gets the verdict it
    /// expects under the page's rules. Known gaps (`todo`) are listed, not failed.
    #[test]
    fn fixtures() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/shield");
        let mut failures = Vec::new();
        let mut pages = 0;
        for dir in std::fs::read_dir(&root).unwrap() {
            let dir = dir.unwrap().path();
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            let fixture = fixture::Fixture::read(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
            let checked = fixture.check(&shipped_stand_ins());
            for open in checked.open {
                println!("{name}, open: {open}");
            }
            failures.extend(checked.failures.into_iter().map(|f| format!("{name}: {f}")));
            pages += 1;
        }
        assert!(pages > 0, "no fixtures in {}", root.display());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The stand-ins pack as it ships.
    fn shipped_stand_ins() -> Vec<Resource> {
        let pack = include_str!("../../../packs/shield-core/stand-ins.json");
        stand_ins(pack).unwrap()
    }

    #[test]
    fn a_redirect_rule_answers_with_a_stand_in() {
        let shield = Shield::new(engine(""), []);
        shield.set_stand_ins(shipped_stand_ins());
        shield.set_engine(engine(
            "||ads.example/gpt.js$script,redirect=googletagservices_gpt.js\n\
             ||ads.example^\n\
             ||cdn.example/ga.js$script,redirect-rule=google-analytics_analytics.js\n\
             ||ads.example/missing.js$redirect=no-such-stand-in.js",
        ));
        let verdict = |url: &str| shield.check(&request(url, PAGE, ResourceKind::Script));
        match verdict("https://ads.example/gpt.js") {
            Verdict::Redirect(stand_in) => {
                assert_eq!(stand_in.mime, "application/javascript");
                assert!(
                    std::str::from_utf8(&stand_in.body)
                        .unwrap()
                        .contains("googletag")
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(verdict("https://ads.example/other.js"), Verdict::Block);
        // A `redirect-rule` says how to block, not what: nothing blocks this one.
        assert_eq!(verdict("https://cdn.example/ga.js"), Verdict::Allow);
        // A stand-in the pack does not have: blocked.
        assert_eq!(verdict("https://ads.example/missing.js"), Verdict::Block);
        // The stand-ins carry over to an engine that takes over later.
        shield.set_engine(engine("||t.example/a.js$script,redirect=noop.js"));
        let noop = verdict("https://t.example/a.js");
        assert!(
            matches!(noop, Verdict::Redirect(StandIn { ref mime, .. }) if mime == "application/javascript")
        );
    }

    #[test]
    fn the_integrity_allowlist_beats_every_list() {
        let shield = Shield::new(
            engine("||captcha.example^$important\n||pay.example^\n||ads.example^"),
            [],
        );
        shield.set_integrity("||captcha.example^\n||pay.example/checkout/");
        let verdict =
            |url: &str| verdict_name(&shield.check(&request(url, PAGE, ResourceKind::Script)));
        assert_eq!(verdict("https://captcha.example/api.js"), "allow");
        assert_eq!(verdict("https://pay.example/checkout/v3.js"), "allow");
        assert_eq!(verdict("https://pay.example/pixel.js"), "block");
        assert_eq!(verdict("https://ads.example/a.js"), "block");
        // The shipped list parses and covers the big CAPTCHA providers.
        let shield_all = Shield::new(engine("||hcaptcha.com^\n||recaptcha.net^"), []);
        shield_all.set_integrity(include_str!("../../../packs/shield-core/integrity.txt"));
        for url in [
            "https://js.hcaptcha.com/1/api.js",
            "https://www.recaptcha.net/recaptcha/api.js",
        ] {
            let asked = request(url, PAGE, ResourceKind::Script);
            assert_eq!(verdict_name(&shield_all.check(&asked)), "allow", "{url}");
        }
        // The providers' telemetry, which the lists block on purpose, stays blocked.
        let telemetry = request("https://a.hcaptcha.com/x", PAGE, ResourceKind::Xhr);
        assert_eq!(shield_all.check(&telemetry), Verdict::Block);
    }

    #[test]
    fn type_names_go_both_ways() {
        for name in ["main_frame", "xmlhttprequest", "other"] {
            assert_eq!(type_name(kind_named(name).unwrap()), name);
        }
        assert_eq!(kind_named("xhr"), None);
    }

    #[test]
    fn a_debug_engine_names_the_rules_that_decided() {
        let mut set = adblock::lists::FilterSet::new(true);
        set.add_filter_list("||ads.example^".into(), Default::default());
        set.add_filter_list("@@||ads.example/ok.js".into(), Default::default());
        let shield = Shield::new(adblock::Engine::new_with_filter_set_no_optimize(set), []);
        let rules = |url: &str| shield.rules_matched(&request(url, PAGE, ResourceKind::Script));
        let rule = |line: &str, list| (line.to_owned(), Some(list));
        assert_eq!(
            rules("https://ads.example/a.js"),
            [rule("||ads.example^", 0)]
        );
        assert_eq!(
            rules("https://ads.example/ok.js"),
            [rule("||ads.example^", 0), rule("@@||ads.example/ok.js", 1)]
        );
        assert!(rules("https://news.example/app.js").is_empty());
    }

    #[test]
    fn a_sites_recipes_come_before_the_lists_there_and_nowhere_else() {
        let lists = "||cdn.example/player.js\n\
                     news.example##.ok-box\n\
                     ##.generic-ad";
        let shield = Shield::new(engine(lists), []);
        let limits = include_str!("../../../packs/shield-core/recipe-limits.json");
        let limits = renegade_recipes::Limits::from_json(limits).unwrap();
        let recipe = serde_json::json!({
            "id": "user:news.example:1",
            "site": "news.example",
            "origin": "user",
            "version": 1,
            "created": "2026-11-24",
            "match": ["*://news.example/article/*"],
            "filters": [
                "||ads.example^",
                "@@||cdn.example/player.js",
                "news.example##.sidebar-ad",
                "news.example#@#.ok-box",
            ],
            "steps": [{ "do": "remove", "sel": "#banner" }],
        });
        let recipe = renegade_recipes::validate(&recipe.to_string(), &limits).unwrap();
        shield.set_recipes(&renegade_recipes::compile(&[&recipe]));
        let other = "https://other.example/article/1";
        let verdict =
            |url: &str, page: &str| shield.check(&request(url, page, ResourceKind::Script));
        // The recipe's block and its exception, on its site only.
        assert_eq!(verdict("https://ads.example/a.js", PAGE), Verdict::Block);
        assert_eq!(verdict("https://ads.example/a.js", other), Verdict::Allow);
        assert_eq!(
            verdict("https://cdn.example/player.js", PAGE),
            Verdict::Allow
        );
        assert_eq!(
            verdict("https://cdn.example/player.js", other),
            Verdict::Block
        );
        // Its cosmetic rules join the lists', and its `#@#` takes a list's rule off.
        let hide = shield.cosmetic(PAGE).hide;
        assert!(hide.contains(&".sidebar-ad".to_owned()) && !hide.contains(&".ok-box".to_owned()));
        assert!(
            !shield
                .cosmetic(other)
                .hide
                .contains(&".sidebar-ad".to_owned())
        );
        // Its steps, for the frames of its site that its patterns match.
        assert_eq!(shield.steps(PAGE)[0]["id"], "user:news.example:1");
        assert_eq!(shield.steps(PAGE)[0]["steps"][0]["sel"], "#banner");
        assert_eq!(shield.steps("https://news.example/"), serde_json::json!([]));
        assert_eq!(shield.steps(other), serde_json::json!([]));
        // The agent gets them where Shield is not paused.
        let start = || match agent::hear(&shield, PAGE, PAGE, r#"{"t":"start"}"#) {
            agent::Heard::Answer(answer) => {
                serde_json::from_str::<serde_json::Value>(&answer).unwrap()
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(start()["steps"].as_array().map(Vec::len), Some(1));
        shield.set_paused("news.example", true);
        assert_eq!(start()["steps"], serde_json::json!([]));
        assert_ne!(verdict("https://ads.example/a.js", PAGE), Verdict::Block);
    }
}
