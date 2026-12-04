//! Cookie Monster (docs/specs/shield.md): cookie banners answered with "reject everything but
//! what is strictly necessary", never "accept". The page agent runs DuckDuckGo's autoconsent
//! (the `consent` pack) in the page: a consent platform's own opt-out path (its rules), a banner
//! no rule names but whose buttons say "reject" (its heuristics), a banner hidden where no
//! refusal exists (its cosmetic rules); and, last, the agent hides a banner nothing handled, with
//! the pack's words. Pausing Shield on the page or the site turns all of it off: the way back.

use crate::Error;
use serde_json::{Value, json};

/// The name the agent loads autoconsent by.
pub const LIBRARY: &str = "consent";

/// autoconsent as the agent loads it: one expression giving `{ AutoConsent, filterCompactRules,
/// rules }`, from its CommonJS build (`runtime`) and its compact rules (`rules`, checked).
pub fn library(runtime: &str, rules: &str) -> Result<String, Error> {
    compact(rules)?;
    Ok(format!(
        "(() => {{\n\
         const module = {{ exports: {{}} }};\n\
         (function (module, exports) {{\n{runtime}\n}})(module, module.exports);\n\
         const lib = module.exports;\n\
         return {{ AutoConsent: lib.default, filterCompactRules: lib.filterCompactRules, rules: {rules} }};\n\
         }})()"
    ))
}

/// What the agent starts with for Cookie Monster: `frames`, the addresses of frames inside a page
/// that load autoconsent (its frame rules' own patterns, and the pack's), and `words`, a cookie
/// banner's, for the last resort. From the compact `rules` and the pack's `consent.json`.
pub fn tables(rules: &str, pack: &str) -> Result<Value, Error> {
    let rules = compact(rules)?;
    let pack: Value =
        serde_json::from_str(pack).map_err(|_| Error::Pack("consent.json is not JSON"))?;
    let range = &rules["index"]["frameRuleRange"];
    let (start, end) = (range[0].as_u64(), range[1].as_u64());
    let all = rules["r"].as_array().map_or(&[][..], Vec::as_slice);
    let frame_rules = match (start, end) {
        (Some(start), Some(end)) => all
            .get(start as usize..end as usize)
            .ok_or(Error::Pack("rules.json: frame rules out of range"))?,
        _ => return Err(Error::Pack("rules.json: no frame rules")),
    };
    let strings = |key: &str| pack[key].as_array().map_or(&[][..], Vec::as_slice).iter();
    // A rule's own pattern is its fourth field; empty: any frame, which is too many to load
    // autoconsent in (ponytail: two rules, for banners shown in frames anywhere).
    let mut frames: Vec<&str> = frame_rules
        .iter()
        .filter_map(|rule| rule[3].as_str().filter(|p| !p.is_empty()))
        .collect();
    frames.extend(strings("frames").filter_map(Value::as_str));
    frames.sort_unstable();
    frames.dedup();
    let words: Option<Vec<&str>> = strings("words")
        .map(|w| {
            let w = w.as_str()?.trim();
            let fits = !w.is_empty() && w.chars().count() <= 40 && !w.chars().any(char::is_control);
            fits.then_some(w)
        })
        .collect();
    let words = words.ok_or(Error::Pack("consent.json: a word is not short text"))?;
    if frames.iter().any(|f| f.len() > 500) || frames.len() > 500 || words.len() > 500 {
        return Err(Error::Pack("consent.json: too long"));
    }
    Ok(json!({ "frames": frames, "words": words }))
}

/// autoconsent's compact rules, as far as they are read here.
fn compact(rules: &str) -> Result<Value, Error> {
    let rules: Value =
        serde_json::from_str(rules).map_err(|_| Error::Pack("rules.json is not JSON"))?;
    let shaped = rules["v"].is_u64()
        && rules["s"].is_array()
        && rules["r"].is_array()
        && rules["index"].is_object();
    shaped
        .then_some(rules)
        .ok_or(Error::Pack("rules.json: not autoconsent's compact rules"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNTIME: &str = include_str!("../../../packs/consent/autoconsent.js");
    const RULES: &str = include_str!("../../../packs/consent/rules.json");
    const PACK: &str = include_str!("../../../packs/consent/consent.json");

    #[test]
    fn the_shipped_pack_makes_a_library_and_tables() {
        let library = library(RUNTIME, RULES).unwrap();
        assert!(library.starts_with("(() => {") && library.ends_with("})()"));
        // The runtime keeps its "use strict" as the first statement of its function.
        assert!(library.contains("(function (module, exports) {\n// @duckduckgo/autoconsent"));
        let tables = tables(RULES, PACK).unwrap();
        let frames = tables["frames"].as_array().unwrap();
        // The frame rules' own patterns, and Sourcepoint's from the pack.
        assert!(frames.len() > 20);
        assert!(
            frames
                .iter()
                .any(|f| f.as_str().unwrap().contains("sp-prod"))
        );
        let words = tables["words"].as_array().unwrap();
        assert!(words.contains(&json!("cookie")) && words.contains(&json!("einwilligung")));
    }

    #[test]
    fn a_broken_pack_is_refused() {
        assert!(library(RUNTIME, "{}").is_err());
        assert!(library(RUNTIME, "not json").is_err());
        let rules = r#"{"v":1,"s":[],"r":[[1,"a","","^https://a\\.example/",11]],"index":{"frameRuleRange":[0,1]}}"#;
        let ok = tables(rules, r#"{"frames":[],"words":["cookie"]}"#).unwrap();
        assert_eq!(ok["frames"], json!(["^https://a\\.example/"]));
        assert!(tables(rules, r#"{"words":["cook\nie"]}"#).is_err());
        assert!(tables(rules, r#"{"words":[""]}"#).is_err());
        let outside = r#"{"v":1,"s":[],"r":[],"index":{"frameRuleRange":[0,5]}}"#;
        assert!(tables(outside, "{}").is_err());
    }
}
