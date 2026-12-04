//! Site recipes in the app (docs/specs/recipes.md): the stored ones, validated again at start and
//! compiled into Shield, and what Settings › Shield's site fixes do with them: import, switch
//! off, roll back, delete, and show the JSON to copy.
//!
//! Every version kept, the newest of a site and origin is the one in use. Recipes from Shield's
//! layer 3 and the verifier (origins `auto` and `verifier`) are saved the same way, with
//! [`Recipes::save`], once those exist.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use renegade_recipes::{
    Limits, Origin, Probe, Recipe, Reforge, compile, fingerprint, url_matches, validate,
};
use renegade_shield::Shield;
use renegade_shield::reinsert::{Owners, refuses_own};
use renegade_store::{Setting, StoredRecipe, Writer};
use serde_json::{Value, json};

/// The AI's fixes whose site changed under them (Upkeep, D98): their ids, one a line.
pub const UPKEEP_DRIFTED: Setting<String> = Setting::new("upkeep.drifted");
/// When each site's AI fix was last checked, by Upkeep's schedule or on the user's own visit
/// (D148): a JSON object of site to milliseconds since 1970.
pub const UPKEEP_CHECKED: Setting<String> = Setting::new("upkeep.checked");

/// How many pages in a row must miss a fix's fingerprint before it counts as drifted: one
/// page of a site can lack what another has (a home page has no article body).
const DRIFT_PAGES: u8 = 3;

/// The probe the page agent answers for a fingerprint's selector: on the page, seen or not, or
/// acted on by a step (which may have removed it). Not in the recipe vocabulary.
const MATCH: &str = "match";

/// The versions kept for each site and origin, as the store keeps them.
const VERSIONS: usize = 5;

/// Whether `recipe`'s patterns take the page at `url`: no pattern means every page.
fn takes(recipe: &Recipe, url: &str) -> bool {
    recipe.matches.is_empty() || recipe.matches.iter().any(|p| url_matches(url, p))
}

/// The selectors of an extractor's fields: the title, then the optional fields that are set.
fn extractor_fields(reforge: &Reforge) -> Vec<String> {
    let f = &reforge.fields;
    let rest = [&f.byline, &f.date, &f.body, &f.media, &f.next];
    std::iter::once(&f.title)
        .chain(rest.into_iter().flatten())
        .map(|f| f.sel.clone())
        .collect()
}

#[derive(Default)]
pub struct Recipes {
    limits: Limits,
    /// Every version kept, by site, origin and version.
    kept: Vec<Kept>,
    /// The AI's fixes in use whose fingerprint the site's pages stopped matching (D98).
    pub drifted: BTreeSet<String>,
    /// By fix: the last page judged, and how many pages in a row missed its fingerprint.
    misses: HashMap<String, (u64, u8)>,
    /// When each site's AI fix was last checked (D148), in milliseconds since 1970.
    pub checked: BTreeMap<String, i64>,
}

struct Kept {
    recipe: Recipe,
    enabled: bool,
}

impl Kept {
    fn group(&self) -> (&str, Origin) {
        (&self.recipe.site, self.recipe.origin)
    }
}

impl Recipes {
    /// The stored recipes, each validated again (the limits may have narrowed since): one that
    /// no longer passes stays stored, unused.
    pub fn open(stored: Vec<StoredRecipe>, limits: Limits) -> Self {
        let mut kept = Vec::new();
        for stored in stored {
            match validate(&stored.json, &limits) {
                Ok(recipe) if recipe.id == stored.id => kept.push(Kept {
                    recipe,
                    enabled: stored.enabled,
                }),
                Ok(_) => log::warn!("recipe {} is not used: its JSON has another id", stored.id),
                Err(e) => log::warn!("recipe {} is not used: {e}", stored.id),
            }
        }
        let mut recipes = Self {
            limits,
            kept,
            ..Self::default()
        };
        recipes.sort();
        recipes
    }

    /// What recipes are checked against (the `shield-core` pack's `recipe-limits.json`).
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    fn sort(&mut self) {
        let key = |k: &Kept| (k.recipe.site.clone(), k.recipe.origin, k.recipe.version);
        self.kept.sort_by_key(key);
    }

    /// The version in use of each site and origin: the newest kept.
    fn current(&self) -> impl Iterator<Item = &Kept> {
        let kept = &self.kept;
        kept.iter()
            .enumerate()
            .filter(|(i, k)| kept.get(i + 1).is_none_or(|next| next.group() != k.group()))
            .map(|(_, k)| k)
    }

    /// The recipe of `site` and `origin` in use, on or off.
    pub fn in_use(&self, site: &str, origin: Origin) -> Option<&Recipe> {
        let mut current = self.current();
        current
            .find(|k| k.group() == (site, origin))
            .map(|k| &k.recipe)
    }

    /// The extractor for the page at `url` of `site` (Reforge): of the recipes in use that are
    /// on and whose patterns take the page, the last in merge order (the user's over the AI's
    /// over a pack's).
    pub fn extractor(&self, site: &str, url: &str) -> Option<Reforge> {
        (self.current())
            .filter(|k| k.enabled && k.recipe.site == site && takes(&k.recipe, url))
            .filter_map(|k| k.recipe.reforge.clone())
            .last()
    }

    /// Gives Shield the recipes in use that are on.
    pub fn apply(&self, shield: &Shield) {
        let on = self.current().filter(|k| k.enabled).map(|k| &k.recipe);
        // The AI's fixes are checked on every page of their site against their fingerprint
        // (Upkeep, D98), by probes the verifier runs.
        let mut on: Vec<Recipe> = on.cloned().collect();
        for recipe in on.iter_mut().filter(|r| r.origin == Origin::Forge) {
            let sels = fingerprint(recipe).selectors.into_iter();
            recipe.probes.extend(sels.map(|sel| Probe {
                expect: MATCH.to_owned(),
                sel,
                chars: None,
            }));
        }
        shield.set_recipes(&compile(&on.iter().collect::<Vec<&Recipe>>()));
    }

    /// Upkeep (D98): the site's AI fix judged on page `page` (a counter of pages started), by
    /// the verifier's failed probes. Missing more than half its fingerprint on `DRIFT_PAGES`
    /// pages in a row, it is drifted; a page that matches takes that back. An extractor's fields
    /// count only on the pages its patterns take (`url`), not on a home page they never apply to.
    /// True when this page made the fix drifted.
    pub fn upkeep(
        &mut self,
        store: &Writer,
        site: &str,
        page: u64,
        url: &str,
        failed: &[String],
    ) -> bool {
        let fix = self
            .current()
            .find(|k| k.enabled && k.group() == (site, Origin::Forge));
        let Some(recipe) = fix.map(|k| &k.recipe) else {
            return false;
        };
        let fields = recipe
            .reforge
            .as_ref()
            .filter(|_| !takes(recipe, url))
            .map_or_else(Vec::new, extractor_fields);
        let sels: Vec<String> = (fingerprint(recipe).selectors.into_iter())
            .filter(|s| !fields.contains(s))
            .collect();
        // A page the extractor does not take says nothing about an extractor-only fix: it neither
        // resets the streak nor clears drift.
        if sels.is_empty() {
            return false;
        }
        let missing = sels
            .iter()
            .filter(|s| failed.contains(&format!("{MATCH} {s}")))
            .count();
        let id = recipe.id.clone();
        let misses = self.misses.entry(id.clone()).or_default();
        let (changed, drifted) = if missing * 2 <= sels.len() {
            *misses = (page, 0);
            (self.drifted.remove(&id), false)
        } else if misses.0 == page && misses.1 > 0 {
            (false, false) // a later look at the same page
        } else {
            *misses = (page, misses.1.saturating_add(1));
            let now = misses.1 >= DRIFT_PAGES && self.drifted.insert(id);
            (now, now)
        };
        if changed {
            let current: Vec<String> = self.current().map(|k| k.recipe.id.clone()).collect();
            self.drifted.retain(|id| current.contains(id));
            store.set(
                UPKEEP_DRIFTED,
                &self.drifted.iter().cloned().collect::<Vec<_>>().join(
                    "
",
                ),
            );
        }
        drifted
    }

    /// Forge's ad check (D107): the AI's fix `id`, on trial, found nothing on its page: none of
    /// its fingerprint's selectors (the extractor's fields aside) matched an element, hidden or
    /// not, so it cannot have hidden the ads it was written for. `failed`: the verifier's failed
    /// `match` probes. A fix of network rules only is not judged so.
    pub fn matched_nothing(&self, id: &str, failed: &[String]) -> bool {
        let Some(recipe) = self
            .current()
            .find(|k| k.recipe.id == id)
            .map(|k| &k.recipe)
        else {
            return false;
        };
        let fields = recipe
            .reforge
            .as_ref()
            .map_or_else(Vec::new, extractor_fields);
        let sels: Vec<String> = (fingerprint(recipe).selectors.into_iter())
            .filter(|s| !fields.contains(s))
            .collect();
        !sels.is_empty()
            && sels
                .iter()
                .all(|s| failed.contains(&format!("{MATCH} {s}")))
    }

    /// The sites whose AI fix Upkeep checks (D98, D148): an AI fix in use and on.
    pub fn upkept(&self) -> Vec<&str> {
        let forge = self
            .current()
            .filter(|k| k.enabled && k.recipe.origin == Origin::Forge);
        forge.map(|k| k.recipe.site.as_str()).collect()
    }

    /// `site`'s AI fix was checked at `now` (milliseconds since 1970), by Upkeep's schedule or a
    /// visit; kept when the last one is an hour old or more, so a visit is not a write.
    pub fn check(&mut self, store: &Writer, site: &str, now: i64) {
        const HOUR: i64 = 3_600_000;
        if self.checked.get(site).is_some_and(|&at| now - at < HOUR) {
            return;
        }
        self.checked.insert(site.to_owned(), now);
        store.set(UPKEEP_CHECKED, &json!(self.checked).to_string());
    }

    /// Whether the AI's fix in use for `site` is drifted.
    pub fn is_drifted(&self, site: &str) -> bool {
        (self.in_use(site, Origin::Forge)).is_some_and(|r| self.drifted.contains(&r.id))
    }

    /// Imports a recipe (pasted in Settings, or a shared file): as the user's, its script left
    /// out (recipes.md), the next version of the user's recipe for its site, created `today`;
    /// then validated like any. Its id, or why it was refused.
    pub fn import(&mut self, store: &Writer, text: &str, today: &str) -> Result<String, String> {
        let mut value: Value =
            serde_json::from_str(text).map_err(|e| format!("This is not JSON: {e}."))?;
        let Some(object) = value.as_object_mut() else {
            return Err("This is not a recipe: a recipe is a JSON object.".into());
        };
        let site = object
            .get("site")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let site = site.to_owned();
        let version = self.next_version(&site, Origin::User);
        object.remove("script");
        object.insert("origin".into(), json!(Origin::User));
        object.insert("version".into(), json!(version));
        object.insert(
            "id".into(),
            json!(Recipe::id_for(Origin::User, &site, version)),
        );
        object.insert("created".into(), json!(today));
        let recipe =
            validate(&value.to_string(), &self.limits).map_err(|e| format!("Refused: {e}."))?;
        Ok(self.save(store, recipe))
    }

    /// The version the next recipe of `site` and `origin` gets.
    pub fn next_version(&self, site: &str, origin: Origin) -> u32 {
        let same = self.kept.iter().filter(|k| k.group() == (site, origin));
        same.map(|k| k.recipe.version).max().unwrap_or(0) + 1
    }

    /// Saves a recipe the validator passed, switched on; the oldest versions past the last
    /// five of its site and origin are forgotten. Its id.
    pub fn save(&mut self, store: &Writer, recipe: Recipe) -> String {
        let id = recipe.id.clone();
        store.save_recipe(StoredRecipe {
            id: id.clone(),
            site: recipe.site.clone(),
            origin: recipe.origin.name().to_owned(),
            version: recipe.version,
            // Recipes serialize: the derived `Serialize` of plain data.
            json: serde_json::to_string(&recipe).unwrap_or_default(),
            enabled: true,
        });
        let group = (recipe.site.clone(), recipe.origin);
        self.kept.retain(|k| k.recipe.id != id);
        self.kept.push(Kept {
            recipe,
            enabled: true,
        });
        self.sort();
        let same: Vec<usize> = (0..self.kept.len())
            .filter(|&i| self.kept[i].group() == (group.0.as_str(), group.1))
            .collect();
        if same.len() > VERSIONS {
            self.kept.drain(same[0]..same[same.len() - VERSIONS]);
        }
        id
    }

    /// A fix Shield made for `site` by itself: the lists in `fix` (`filters`, `steps`, `asked`)
    /// join those of the site's recipe of `origin` (`auto` from layer 3's attribution and the
    /// pixel heuristic, `verifier` from the verifier), as its next version, created `today`;
    /// what it has already is not added again. Its id (unchanged when nothing was new), or why
    /// the validator refused it.
    pub fn add(
        &mut self,
        store: &Writer,
        origin: Origin,
        site: &str,
        fix: Value,
        today: &str,
    ) -> Result<String, String> {
        let current = self.current().find(|k| k.group() == (site, origin));
        let purpose = match origin {
            Origin::Verifier => "breakage",
            _ => "ads",
        };
        let mut recipe = current
            .and_then(|k| serde_json::to_value(&k.recipe).ok())
            .unwrap_or_else(|| json!({ "site": site, "origin": origin, "purpose": [purpose] }));
        let mut new = false;
        for (field, items) in fix.as_object().into_iter().flatten() {
            if !recipe[field].is_array() {
                recipe[field] = json!([]);
            }
            let Some(list) = recipe[field].as_array_mut() else {
                continue;
            };
            for item in items.as_array().into_iter().flatten() {
                if !list.contains(item) {
                    list.push(item.clone());
                    new = true;
                }
            }
        }
        if let Some(current) = current.filter(|_| !new) {
            return Ok(current.recipe.id.clone());
        }
        let version = self.next_version(site, origin);
        recipe["id"] = json!(Recipe::id_for(origin, site, version));
        recipe["version"] = json!(version);
        recipe["created"] = json!(today);
        let recipe = validate(&recipe.to_string(), &self.limits).map_err(|e| e.to_string())?;
        Ok(self.save(store, recipe))
    }

    /// Takes out of each site's automatic recipe in use the refusals of the site's own scripts
    /// (`renegade_shield::reinsert::refuses_own`), as its next version; with nothing left, the
    /// site's automatic recipe is deleted. Found on 2026-12-01: Reddit's script bundle, refused
    /// as another site's, stopped its videos.
    pub fn forget_own_refusals(&mut self, store: &Writer, owners: &Owners) {
        let stale: Vec<Recipe> = (self.current())
            .filter(|k| k.recipe.origin == Origin::Auto)
            .filter(|k| (k.recipe.filters.iter()).any(|f| refuses_own(&k.recipe.site, f, owners)))
            .map(|k| k.recipe.clone())
            .collect();
        for mut recipe in stale {
            log::info!(
                "Shield: {} refused the site's own script: taken out",
                recipe.id
            );
            let site = recipe.site.clone();
            recipe.filters.retain(|f| !refuses_own(&site, f, owners));
            // What an automatic recipe holds (`add`): with none of it left, no recipe at all.
            let empty =
                recipe.filters.is_empty() && recipe.steps.is_empty() && recipe.asked.is_empty();
            let value = serde_json::to_value(&recipe).ok().filter(|_| !empty);
            let Some(mut value) = value else {
                self.delete(store, &recipe.id);
                continue;
            };
            let version = self.next_version(&site, Origin::Auto);
            value["id"] = json!(Recipe::id_for(Origin::Auto, &site, version));
            value["version"] = json!(version);
            match validate(&value.to_string(), &self.limits) {
                Ok(next) => {
                    self.save(store, next);
                }
                Err(_) => {
                    self.delete(store, &recipe.id);
                }
            }
        }
    }

    /// Takes a version of Shield's own back (a trial it failed): the one before it is used
    /// again, or, with none, the site has no such recipe any more.
    pub fn take_back(&mut self, store: &Writer, id: &str) -> bool {
        self.roll_back(store, id) || self.delete(store, id)
    }

    /// A pack's recipe (the `sites` pack, built in), kept like any so that it can be switched
    /// off and rolled back; a version the store has already is left as it is (switched off,
    /// it stays off).
    pub fn install(&mut self, store: &Writer, json: &str) -> Result<String, String> {
        let recipe = validate(json, &self.limits).map_err(|e| e.to_string())?;
        if recipe.origin != Origin::Pack {
            return Err(format!("{} is not a pack's recipe", recipe.id));
        }
        if self.kept.iter().any(|k| k.recipe.id == recipe.id) {
            return Ok(recipe.id);
        }
        Ok(self.save(store, recipe))
    }

    /// Switches the recipe in use `id` on or off.
    pub fn set_enabled(&mut self, store: &Writer, id: &str, on: bool) -> bool {
        let Some(kept) = self.kept.iter_mut().find(|k| k.recipe.id == id) else {
            return false;
        };
        kept.enabled = on;
        store.set_recipe_enabled(id, on);
        true
    }

    /// Rolls the recipe in use `id` back: it is deleted, and the version before it is used, on.
    pub fn roll_back(&mut self, store: &Writer, id: &str) -> bool {
        let Some(at) = self.kept.iter().position(|k| k.recipe.id == id) else {
            return false;
        };
        let older = at
            .checked_sub(1)
            .filter(|&i| self.kept[i].group() == self.kept[at].group());
        let newest = self
            .kept
            .get(at + 1)
            .is_none_or(|n| n.group() != self.kept[at].group());
        let (Some(older), true) = (older, newest) else {
            return false;
        };
        self.kept[older].enabled = true;
        store.set_recipe_enabled(&self.kept[older].recipe.id, true);
        store.delete_recipe(id);
        self.kept.remove(at);
        true
    }

    /// Deletes the recipe `id` with every version of its site and origin.
    pub fn delete(&mut self, store: &Writer, id: &str) -> bool {
        let Some(kept) = self.kept.iter().find(|k| k.recipe.id == id) else {
            return false;
        };
        let group = (kept.recipe.site.clone(), kept.recipe.origin);
        self.kept.retain(|k| {
            let gone = k.group() == (group.0.as_str(), group.1);
            if gone {
                store.delete_recipe(&k.recipe.id);
            }
            !gone
        });
        true
    }

    /// Deletes every recipe for `site` but the packs' (which are Renegade's, not what it learned
    /// about the user, and come back with the pack): Scrub's "Site fixes". How many went.
    pub fn forget_site(&mut self, store: &Writer, site: &str) -> usize {
        let before = self.kept.len();
        self.kept.retain(|k| {
            let gone = k.recipe.site == site && k.recipe.origin != Origin::Pack;
            if gone {
                store.delete_recipe(&k.recipe.id);
            }
            !gone
        });
        before - self.kept.len()
    }

    /// The recipes in use, for Settings: each with what it does and its JSON.
    pub fn json(&self) -> Value {
        let current = self.current().map(|k| {
            let r = &k.recipe;
            let older = self.kept.iter().filter(|o| o.group() == k.group()).count() - 1;
            json!({
                "id": r.id,
                "site": r.site,
                "origin": r.origin,
                "version": r.version,
                "created": r.created,
                "purpose": r.purpose,
                "filters": r.filters.len(),
                "steps": r.steps.len(),
                "asked": r.asked.len(),
                "on": k.enabled,
                "older": older,
                "drifted": self.drifted.contains(&r.id),
                "checked": (r.origin == Origin::Forge).then(|| self.checked.get(&r.site)).flatten(),
                "json": serde_json::to_string_pretty(r).unwrap_or_default(),
            })
        });
        Value::Array(current.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits::from_json(include_str!(
            "../../../packs/shield-core/recipe-limits.json"
        ))
        .unwrap()
    }

    fn writer() -> Writer {
        renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer()
    }

    const PAGE: &str = "https://news.example/story";

    fn blocks(shield: &Shield) -> bool {
        let request = renegade_engine::Request {
            url: "https://ads.example/a.js".into(),
            method: "GET".into(),
            source: PAGE.into(),
            page: PAGE.into(),
            kind: renegade_engine::ResourceKind::Script,
            ..renegade_engine::Request::default()
        };
        shield.check(&request) == renegade_engine::Verdict::Block
    }

    #[test]
    fn an_import_becomes_the_users_next_version_and_rolls_back() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let dir = std::env::temp_dir().join("renegade-app-test-recipes");
        let shield = crate::shield::ShieldLists::open(dir, Vec::new(), None, Vec::new(), "").shield;
        let text = r###"{ "id": "pack:news.example:9", "site": "news.example", "origin": "pack",
            "version": 9, "created": "2020-01-01", "script": "alert(1)", "filters": ["||ads.example^"] }"###;
        // As the user's, without its script.
        assert_eq!(
            recipes.import(&store, text, "2026-11-24").unwrap(),
            "user:news.example:1"
        );
        recipes.apply(&shield);
        assert!(blocks(&shield));
        let listed = recipes.json();
        assert_eq!(listed[0]["origin"], "user");
        assert!(!listed[0]["json"].as_str().unwrap().contains("script"));
        // A second import is version 2, with nothing to block; rolling it back brings 1 back.
        let second =
            r###"{ "site": "news.example", "steps": [{ "do": "remove", "sel": "#wall" }] }"###;
        assert_eq!(
            recipes.import(&store, second, "2026-11-24").unwrap(),
            "user:news.example:2"
        );
        recipes.apply(&shield);
        assert!(!blocks(&shield));
        assert_eq!(recipes.json()[0]["older"], 1);
        assert!(
            !recipes.roll_back(&store, "user:news.example:1"),
            "not the one in use"
        );
        assert!(recipes.roll_back(&store, "user:news.example:2"));
        recipes.apply(&shield);
        assert!(blocks(&shield));
        assert!(
            !recipes.roll_back(&store, "user:news.example:1"),
            "nothing older"
        );
        // Off, then gone; and what the store has comes back the same.
        assert!(recipes.set_enabled(&store, "user:news.example:1", false));
        recipes.apply(&shield);
        assert!(!blocks(&shield));
        store.flush();
        assert!(recipes.delete(&store, "user:news.example:1"));
        assert_eq!(recipes.json(), json!([]));
    }

    #[test]
    fn an_ai_fix_on_trial_that_matched_nothing_left_the_ads() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let fix = json!({ "filters": ["news.example##.ad-rail", "news.example##.promo"] });
        (recipes.add(&store, Origin::Forge, "news.example", fix, "2026-11-28")).unwrap();
        // With the site's extractor kept in it.
        let mut recipe = recipes
            .in_use("news.example", Origin::Forge)
            .unwrap()
            .clone();
        let extractor = json!({ "layout": "article", "fields": { "title": { "sel": "h1" } } });
        recipe.reforge = Some(serde_json::from_value(extractor).unwrap());
        let id = recipes.save(&store, recipe);
        let rail = "match .ad-rail".to_owned();
        let gone = [rail.clone(), "match .promo".to_owned()];
        // None of its own selectors on the page (the extractor's title aside): nothing hidden.
        assert!(recipes.matched_nothing(&id, &gone));
        // One of them found something: it did its work.
        assert!(!recipes.matched_nothing(&id, &[rail]));
        assert!(!recipes.matched_nothing("forge:other.example:1", &gone));
        // Network rules only: not judged by selectors.
        let fix = json!({ "filters": ["||ads.example^"] });
        let id = (recipes.add(&store, Origin::Forge, "blog.example", fix, "2026-11-28")).unwrap();
        assert!(!recipes.matched_nothing(&id, &gone));
    }

    #[test]
    fn an_ai_fix_drifts_after_three_pages_miss_its_fingerprint() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let fix = json!({ "filters": ["news.example##.ad-rail", "news.example##.promo"] });
        let id = recipes.add(&store, Origin::Forge, "news.example", fix, "2026-11-27");
        let id = id.unwrap();
        // Its fingerprint goes to the verifier as `match` probes.
        let shield = Shield::new(Default::default(), []);
        recipes.apply(&shield);
        let probes = shield.probes(PAGE);
        assert_eq!(probes[0], json!({ "expect": "match", "sel": ".ad-rail" }));
        let gone = ["match .ad-rail".to_owned(), "match .promo".to_owned()];
        let half = &gone[..1];
        // Half missing is a page of another kind, not drift; later looks at one page count once.
        recipes.upkeep(&store, "news.example", 1, PAGE, half);
        recipes.upkeep(&store, "news.example", 2, PAGE, &gone);
        assert!(!recipes.upkeep(&store, "news.example", 2, PAGE, &gone));
        assert!(!recipes.upkeep(&store, "news.example", 3, PAGE, &gone));
        assert!(!recipes.is_drifted("news.example"));
        // The page that makes it drifted says so, once (the background re-ask, D105).
        assert!(recipes.upkeep(&store, "news.example", 4, PAGE, &gone));
        assert!(recipes.is_drifted("news.example"));
        assert!(!recipes.upkeep(&store, "news.example", 5, PAGE, &gone));
        assert_eq!(recipes.json()[0]["drifted"], true);
        // A page that matches takes it back.
        recipes.upkeep(&store, "news.example", 6, PAGE, &[]);
        assert!(!recipes.is_drifted("news.example"));
        assert!(recipes.drifted.is_empty() && id == "forge:news.example:1");
    }

    #[test]
    fn an_extractors_fields_drift_a_fix_only_on_the_pages_it_applies_to() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let fix = json!({ "filters": ["news.example##.ad-rail"] });
        recipes
            .add(&store, Origin::Forge, "news.example", fix, "2026-11-28")
            .unwrap();
        // The extractor and its patterns go on the fix, as the next version (the save path).
        let mut recipe = recipes
            .in_use("news.example", Origin::Forge)
            .unwrap()
            .clone();
        recipe.matches = vec!["*://news.example/story/*".to_owned()];
        let extractor = json!({ "layout": "article", "fields": {
            "title": { "sel": "h1" }, "body": { "sel": ".story" } } });
        recipe.reforge = Some(serde_json::from_value(extractor).unwrap());
        recipes.save(&store, recipe);
        let home = "https://news.example/";
        let article = "https://news.example/story/1";
        // A home page has the ad rail but no article: the fields are not its fingerprint.
        let home_miss = ["match h1".to_owned(), "match .story".to_owned()];
        for page in 1..=3 {
            assert!(!recipes.upkeep(&store, "news.example", page, home, &home_miss));
        }
        assert!(!recipes.is_drifted("news.example"));
        // Three article pages that miss the whole fingerprint are drifted.
        let gone = [
            "match .ad-rail".to_owned(),
            "match h1".to_owned(),
            "match .story".to_owned(),
        ];
        assert!(!recipes.upkeep(&store, "news.example", 4, article, &gone));
        assert!(!recipes.upkeep(&store, "news.example", 5, article, &gone));
        assert!(recipes.upkeep(&store, "news.example", 6, article, &gone));
        assert!(recipes.is_drifted("news.example"));
    }

    #[test]
    fn an_extractor_only_fix_ignores_pages_its_extractor_does_not_take() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let fix = json!({ "filters": ["news.example##.ad-rail"] });
        recipes
            .add(&store, Origin::Forge, "news.example", fix, "2026-11-28")
            .unwrap();
        // Extractor-only: no filters, so its fingerprint is the extractor's fields alone.
        let mut recipe = recipes
            .in_use("news.example", Origin::Forge)
            .unwrap()
            .clone();
        recipe.filters = Vec::new();
        recipe.matches = vec!["*://news.example/story/*".to_owned()];
        let extractor = json!({ "layout": "article", "fields": {
            "title": { "sel": "h1" }, "body": { "sel": ".story" } } });
        recipe.reforge = Some(serde_json::from_value(extractor).unwrap());
        recipes.save(&store, recipe);
        let home = "https://news.example/";
        let article = "https://news.example/story/1";
        let gone = ["match h1".to_owned(), "match .story".to_owned()];
        // Article misses, with home pages between them: the home pages say nothing.
        assert!(!recipes.upkeep(&store, "news.example", 1, article, &gone));
        assert!(!recipes.upkeep(&store, "news.example", 2, home, &gone));
        assert!(!recipes.upkeep(&store, "news.example", 3, article, &gone));
        assert!(!recipes.upkeep(&store, "news.example", 4, home, &[]));
        assert!(recipes.upkeep(&store, "news.example", 5, article, &gone));
        assert!(recipes.is_drifted("news.example"));
        // A home page does not clear it either.
        assert!(!recipes.upkeep(&store, "news.example", 6, home, &[]));
        assert!(recipes.is_drifted("news.example"));
    }

    #[test]
    fn automatic_fixes_gather_in_the_sites_auto_recipe() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let first = "||cdn.ads.example/a.js^$script,domain=news.example";
        let second = "||cdn.ads.example/b.js^$script,domain=news.example";
        let mut add = |origin, fix| recipes.add(&store, origin, "news.example", fix, "2026-11-24");
        let auto = Origin::Auto;
        let added = add(auto, json!({ "filters": [first] }));
        assert_eq!(added.unwrap(), "auto:news.example:1");
        let added = add(auto, json!({ "filters": [first] }));
        assert_eq!(added.unwrap(), "auto:news.example:1");
        let added = add(auto, json!({ "filters": [second] }));
        assert_eq!(added.unwrap(), "auto:news.example:2");
        // The validator still decides: a rule for another site is refused.
        let elsewhere = "||cdn.ads.example/c.js^$script,domain=other.example";
        assert!(add(auto, json!({ "filters": [elsewhere] })).is_err());
        // The verifier's: a page kept as asked joins its rules, which stay.
        let verifier = Origin::Verifier;
        let added = add(verifier, json!({ "filters": [first] }));
        assert_eq!(added.unwrap(), "verifier:news.example:1");
        let asked = "*://news.example/story?*";
        let added = add(verifier, json!({ "asked": [asked] }));
        assert_eq!(added.unwrap(), "verifier:news.example:2");
        let listed = recipes.json();
        assert_eq!(listed[0]["origin"], "auto");
        assert_eq!(listed[0]["filters"], 2);
        assert_eq!(listed[0]["older"], 1);
        assert_eq!(
            (&listed[1]["filters"], &listed[1]["asked"]),
            (&json!(1), &json!(1))
        );
        assert_eq!(listed[1]["purpose"], json!(["breakage"]));
    }

    #[test]
    fn a_refusal_of_the_sites_own_script_is_taken_out_at_start() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let own = "||www.redditstatic.com/js/concat^$script,domain=reddit.com";
        let ad = "||cdn.ads.example/a.js^$script,domain=reddit.com";
        let fix = json!({ "filters": [own, ad] });
        recipes
            .add(&store, Origin::Auto, "reddit.com", fix, "2026-12-01")
            .unwrap();
        let owners = vec![vec!["reddit.com".to_owned(), "redditstatic.com".to_owned()]];
        recipes.forget_own_refusals(&store, &owners);
        let auto = recipes.in_use("reddit.com", Origin::Auto).unwrap();
        assert_eq!((auto.version, &auto.filters[..]), (2, &[ad.to_owned()][..]));
        // Nothing left: no automatic recipe.
        let mut recipes = Recipes::open(Vec::new(), limits());
        let fix = json!({ "filters": [own] });
        recipes
            .add(&store, Origin::Auto, "reddit.com", fix, "2026-12-01")
            .unwrap();
        recipes.forget_own_refusals(&store, &owners);
        assert!(recipes.in_use("reddit.com", Origin::Auto).is_none());
    }

    #[test]
    fn the_sites_pack_is_installed_once_and_stays_off_when_switched_off() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        let youtube = include_str!("../../../packs/sites/youtube.json");
        assert_eq!(
            recipes.install(&store, youtube).unwrap(),
            "pack:youtube.com:2"
        );
        assert_eq!(recipes.json()[0]["origin"], "pack");
        assert!(recipes.set_enabled(&store, "pack:youtube.com:2", false));
        assert_eq!(
            recipes.install(&store, youtube).unwrap(),
            "pack:youtube.com:2"
        );
        assert_eq!(recipes.json()[0]["on"], false);
        // Only a pack's recipe is installed this way.
        let user = r#"{"id":"user:news.example:1","site":"news.example","origin":"user","version":1,"created":"2026-11-24"}"#;
        assert!(recipes.install(&store, user).is_err());
    }

    #[test]
    fn a_refused_import_says_why_and_keeps_nothing() {
        let store = writer();
        let mut recipes = Recipes::open(Vec::new(), limits());
        for (text, why) in [
            ("not json", "not JSON"),
            ("[1]", "not a recipe"),
            (
                r###"{ "site": "news.example", "filters": ["##.ad"] }"###,
                "filter `##.ad`",
            ),
            (
                r###"{ "site": "news.example", "steps": [{ "do": "remove", "sel": "body" }] }"###,
                "too much of the page",
            ),
            (
                r###"{ "site": "news.example", "evil": 1 }"###,
                "unknown field",
            ),
        ] {
            let error = recipes.import(&store, text, "2026-11-24").unwrap_err();
            assert!(error.contains(why), "{text}: {error}");
        }
        assert_eq!(recipes.json(), json!([]));
    }

    #[test]
    fn stored_recipes_are_checked_again_and_five_versions_kept() {
        let stored = |id: &str, json: &str| StoredRecipe {
            id: id.into(),
            site: "news.example".into(),
            origin: "user".into(),
            version: 1,
            json: json.into(),
            enabled: true,
        };
        let good = r###"{"id":"user:news.example:1","site":"news.example","origin":"user","version":1,"created":"2026-11-24"}"###;
        let bad = r###"{"id":"user:news.example:2","site":"news.example","origin":"user","version":2,"created":"2026-11-24","filters":["##.ad"]}"###;
        let mut recipes = Recipes::open(
            vec![
                stored("user:news.example:1", good),
                stored("user:news.example:2", bad),
                stored("user:news.example:3", good),
            ],
            limits(),
        );
        assert_eq!(recipes.json()[0]["id"], "user:news.example:1");
        let store = writer();
        for _ in 0..6 {
            recipes
                .import(&store, r###"{ "site": "news.example" }"###, "2026-11-24")
                .unwrap();
        }
        assert_eq!(recipes.json()[0]["id"], "user:news.example:7");
        assert_eq!(recipes.json()[0]["older"], 4);
    }
}
