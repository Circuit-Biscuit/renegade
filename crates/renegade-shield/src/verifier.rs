//! The verifier (pipeline station 7, docs/specs/shield.md): what makes blocking safe. The page
//! agent probes a page once it has settled and takes the mildest step down the ladder itself
//! where it can, without a reload: it shows content Shield hid, hides an anti-adblock wall,
//! lets a locked page scroll ([`Fix`]). It tells the app all of it ([`Health`]); the app keeps
//! the fixes as the site's `verifier` recipe ([`kept`]), answers the symbols a refused script
//! would have defined with stand-ins ([`Shield::stand_ins_for`]: `block → redirect`), and judges
//! automatic recipes on their trial.

use crate::{Error, Shield, reinsert::address, site};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::{Map, Value, json};
use std::sync::PoisonError;

/// The `shield-core` pack's `walls.json`, checked: `{"phrases": [...], "gates": [...]}`, each
/// the phrases of every language together, as the agent takes them. `gates` are a login or
/// subscription gate's words: an overlay with one is never hidden (D179).
pub fn walls(text: &str) -> Result<Value, Error> {
    let pack: Value =
        serde_json::from_str(text).map_err(|_| Error::Pack("walls.json is not JSON"))?;
    let empty = Map::new();
    let list = |key: &str| -> Result<Vec<String>, Error> {
        let by_language = pack[key].as_object().unwrap_or(&empty).values();
        let phrases: Option<Vec<String>> = by_language
            .flat_map(|l| l.as_array().map_or(&[][..], Vec::as_slice))
            .map(|phrase| {
                let phrase = phrase.as_str()?.trim();
                let fits = phrase.chars().count() >= 4 && phrase.chars().count() <= 60;
                (fits && !phrase.chars().any(char::is_control)).then(|| phrase.to_lowercase())
            })
            .collect();
        let phrases = phrases.ok_or(Error::Pack("walls.json: a phrase is not short text"))?;
        match phrases.len() > 500 {
            true => Err(Error::Pack("walls.json: too long")),
            false => Ok(phrases),
        }
    };
    Ok(json!({ "phrases": list("phrases")?, "gates": list("gates")? }))
}

/// The `shield-core` pack's script stand-ins as the agent's libraries (`standin:<name>`), for
/// a page that missed a script Shield refused: the verifier names one, and the agent runs it.
pub fn script_stand_ins(pack: &str) -> Result<Vec<(String, String)>, Error> {
    let resources = crate::stand_ins(pack)?;
    let scripts = resources.into_iter().filter(|r| {
        matches!(
            r.kind,
            adblock::resources::ResourceType::Mime(
                adblock::resources::MimeType::ApplicationJavascript
            )
        )
    });
    let scripts = scripts.filter_map(|r| {
        let code = String::from_utf8(BASE64_STANDARD.decode(&r.content).ok()?).ok()?;
        Some((format!("standin:{}", r.name), code))
    });
    Ok(scripts.collect())
}

/// What a page's agent found once the page had settled, read with care (see `agent::hear`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Health {
    /// The page's visible text, in characters, after the agent's fixes.
    pub text: u32,
    pub fixes: Vec<Fix>,
    /// Names the page's scripts found undefined (`googletag is not defined`).
    pub missing: Vec<String>,
    /// The site's recipes' probes that failed, as `expect selector`.
    pub failed: Vec<String>,
    /// The HTTP status the page's document came back with (0: unknown).
    pub status: u16,
    /// The page gist (D144): its main text, cut short, when the app asked for it; else empty.
    pub gist: String,
}

/// A step the agent took to keep a page working.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// It showed an element `rule` hid that held most of the page's text; `list`: a filter
    /// list's rule (which a recipe can except), not a heuristic or another layer's.
    Unhid { rule: String, list: bool },
    /// It hid an anti-adblock wall: a selector naming it alone, where it had one.
    Wall(Option<String>),
    /// It let a page scroll that could not, with nothing over it.
    Unlocked,
}

impl Fix {
    /// What the ledger says, in one line.
    pub fn ledger(&self) -> String {
        match self {
            Fix::Unhid { rule, .. } => {
                format!("verifier: showed what {rule} hid (the page's text)")
            }
            Fix::Wall(_) => "verifier: hid an anti-adblock wall".to_owned(),
            Fix::Unlocked => "verifier: let the page scroll again".to_owned(),
        }
    }
}

/// What of `fixes` the site's `verifier` recipe keeps, so the next visit starts fixed: filter
/// rules and steps, in the recipe vocabulary (the validator still decides).
pub fn kept(site: &str, fixes: &[Fix]) -> (Vec<String>, Vec<Value>) {
    let mut filters = Vec::new();
    let mut steps = Vec::new();
    for fix in fixes {
        match fix {
            Fix::Unhid { rule, list: true } => filters.push(format!("{site}#@#{rule}")),
            Fix::Unhid { .. } => {}
            Fix::Wall(Some(selector)) => {
                steps.push(json!({ "do": "hide", "sel": selector }));
                steps.push(json!({ "do": "unlock-scroll" }));
            }
            Fix::Wall(None) => {}
            Fix::Unlocked => steps.push(json!({ "do": "unlock-scroll" })),
        }
    }
    steps.dedup();
    (filters, steps)
}

impl Shield {
    /// The anti-adblock wall phrases and the gate phrases, as [`walls`] checked them.
    pub fn walls(&self) -> Value {
        self.walls
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sets them, for the tabs opened from now on.
    pub fn set_walls(&self, walls: Value) {
        *self.walls.write().unwrap_or_else(PoisonError::into_inner) = walls;
    }

    /// Of the scripts Shield refused on a page at `page`, those a stand-in replaces that
    /// defines one of the names the page missed: each with that stand-in's name and the rule
    /// that serves it on the site instead (`block → redirect`).
    pub fn stand_ins_for(
        &self,
        page: &str,
        refused: &[&str],
        missing: &[String],
    ) -> Vec<(String, String)> {
        let Some(page_site) = site(page) else {
            return Vec::new();
        };
        let stand_ins = self
            .stand_ins
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let mut found = Vec::new();
        for url in refused {
            let Ok(parsed) = url::Url::parse(url) else {
                continue;
            };
            let (Some(host), Some(script_site)) = (parsed.host_str(), site(url)) else {
                continue;
            };
            // The stand-ins are named after what they replace: `google-analytics.com/analytics.js`.
            let path = parsed.path();
            let names = [
                format!("{}{path}", host.strip_prefix("www.").unwrap_or(host)),
                format!("{script_site}{path}"),
            ];
            let stand_in = stand_ins.iter().find(|r| {
                let named = names.iter().any(|n| r.name == *n || r.aliases.contains(n));
                named && defines(&r.content, missing)
            });
            if let (Some(stand_in), Some(address)) = (stand_in, address(url)) {
                let rule = format!(
                    "{address}$script,redirect={},domain={page_site}",
                    stand_in.name
                );
                found.push((stand_in.name.clone(), rule));
            }
        }
        found.sort();
        found.dedup();
        found
    }
}

/// Whether a stand-in's code (base64) names one of `missing` as a word.
fn defines(content: &str, missing: &[String]) -> bool {
    let Ok(code) = BASE64_STANDARD.decode(content) else {
        return false;
    };
    let code = String::from_utf8_lossy(&code);
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    missing.iter().any(|name| {
        let name = name.split('.').next().unwrap_or(name);
        !name.is_empty()
            && code.match_indices(name).any(|(at, _)| {
                let before = code[..at].chars().next_back();
                let after = code[at + name.len()..].chars().next();
                !before.is_some_and(word) && !after.is_some_and(word)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shield() -> Shield {
        let shield = Shield::new(adblock::Engine::default(), []);
        let pack = include_str!("../../../packs/shield-core/stand-ins.json");
        shield.set_stand_ins(crate::stand_ins(pack).unwrap());
        shield
    }

    const PAGE: &str = "https://www.news.example/story";

    #[test]
    fn a_refused_script_the_page_missed_gets_its_stand_in() {
        let shield = shield();
        let refused = [
            "https://www.google-analytics.com/analytics.js",
            "https://static.chartbeat.com/chartbeat.js",
            "https://tracker.example/t.js",
        ];
        let found = shield.stand_ins_for(PAGE, &refused, &["ga".to_owned()]);
        assert_eq!(
            found,
            [(
                "google-analytics_analytics.js".to_owned(),
                "||www.google-analytics.com/analytics.js^$script,redirect=google-analytics_analytics.js,domain=news.example".to_owned()
            )]
        );
        // A name no stand-in defines, or a script none replaces: nothing.
        assert!(
            shield
                .stand_ins_for(PAGE, &refused, &["notAThing".to_owned()])
                .is_empty()
        );
        assert!(
            shield
                .stand_ins_for(PAGE, &["https://tracker.example/t.js"], &["ga".to_owned()])
                .is_empty()
        );
        // The site the rule names is the page's.
        let chartbeat = shield.stand_ins_for(PAGE, &refused, &["pSUPERFLY".to_owned()]);
        assert!(
            chartbeat
                .iter()
                .all(|(_, rule)| rule.ends_with("domain=news.example"))
        );
    }

    #[test]
    fn the_fixes_a_site_keeps_are_recipe_rules_and_steps() {
        let fixes = [
            Fix::Unhid {
                rule: ".article-wrap".into(),
                list: true,
            },
            Fix::Unhid {
                rule: "heuristic: label \"Ad\"".into(),
                list: false,
            },
            Fix::Wall(Some("#adblock-wall".into())),
            Fix::Wall(None),
            Fix::Unlocked,
        ];
        let (filters, steps) = kept("news.example", &fixes);
        assert_eq!(filters, ["news.example#@#.article-wrap"]);
        assert_eq!(
            steps,
            [
                json!({ "do": "hide", "sel": "#adblock-wall" }),
                json!({ "do": "unlock-scroll" }),
            ]
        );
        assert_eq!(
            Fix::Unlocked.ledger(),
            "verifier: let the page scroll again"
        );
    }

    #[test]
    fn the_wall_phrases_are_checked() {
        let shipped = walls(include_str!("../../../packs/shield-core/walls.json")).unwrap();
        let phrases = shipped["phrases"].as_array().unwrap();
        assert!(phrases.contains(&json!("ad blocker")) && phrases.contains(&json!("werbeblocker")));
        // A login or subscription gate is never taken for an anti-adblock wall (D179).
        let gates = shipped["gates"].as_array().unwrap();
        assert!(
            gates.contains(&json!("sign in to continue"))
                && gates.contains(&json!("nur für abonnenten"))
        );
        assert!(walls(r#"{"phrases": {}, "gates": {"en": ["log"]}}"#).is_err());
        assert!(walls(r#"{"phrases": {"en": ["ad"]}}"#).is_err());
        assert!(walls(r#"{"phrases": {"en": ["ad\nblock"]}}"#).is_err());
        assert!(walls("not json").is_err());
    }
}
