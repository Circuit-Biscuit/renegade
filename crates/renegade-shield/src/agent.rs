//! Layer 2, the document (pipeline station 6): the page agent, `agent.js`, which the engine runs
//! in every `http` and `https` frame of a tab before the page's own scripts, and what the app
//! answers it.
//!
//! The agent hides what the frame's cosmetic rules name with stylesheets (the generic ones before
//! the page is drawn, from the tab's data); it sends the classes and ids the page uses and gets
//! the generic rules those call for; it runs the site's procedural rules and the `shield-core`
//! pack's list-free heuristics, stops the frames a list's rule hides and collapses the gaps
//! hides leave; and it says what it did, rule by rule: the page ledger. Its world is the
//! page's, so everything it says is page content (rule 9): checked, and bounded.
//!
//! The ladder (rule 7) for layer 2 is `stop a frame → hide → allow`: heuristics only hide, and
//! pausing Shield on the page or the site does nothing there.

use crate::{
    Error, Shield, is_http, sponsorblock,
    verifier::{Fix, Health},
};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// The agent, as the engine runs it: an expression giving a function of `send`.
pub const SCRIPT: &str = include_str!("agent.js");

/// The most a message may say: names in a message, rules in a ledger entry, and their lengths.
/// A page made to look bigger than this gets no more.
const NAMES_MAX: usize = 5000;
const NAME_MAX: usize = 256;
const RULES_MAX: usize = 1000;
const RULE_MAX: usize = 1024;
/// The page gist's length, in characters (D144).
pub const GIST_MAX: usize = 1000;

/// What a frame hid, as its agent last said: elements hidden or changed, how many each rule
/// did, and the frames it stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    pub elements: u32,
    pub rules: Vec<(String, u32)>,
    pub frames: u32,
}

/// What Cookie Monster did with a frame's cookie banner, as its agent last said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Consent {
    /// The consent platform or rule (autoconsent's name), or `generic` for the last resort.
    pub cmp: String,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Refused through the platform's own path.
    Refused,
    /// Refused, and the platform's own test says so.
    Checked,
    /// Hidden: there was no way to refuse. Hiding gives no consent.
    Hidden,
    /// Neither refused nor hidden.
    Failed,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Refused => "refused",
            Outcome::Checked => "checked",
            Outcome::Hidden => "hidden",
            Outcome::Failed => "failed",
        }
    }
}

/// What a message from an agent comes to.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// The answer to send back to the agent.
    Answer(String),
    /// The frame's part of the page ledger: it replaces what the frame said before.
    Hidden(Hidden),
    /// The frame's cookie banner, refused or hidden: it replaces what the frame said before.
    Consent(Consent),
    /// The verifier: what the frame's agent found and fixed once its page had settled.
    Health(Health),
    /// Layer 3's attribution: an element `rule` hid was put back while these scripts were in
    /// the call stack, innermost first (see [`crate::reinsert::refusal`]).
    Reinserted {
        rule: String,
        scripts: Vec<String>,
    },
    /// The user clicked or typed on the page, in its top frame (bounce tracking, D49).
    Touched,
    /// Where the page is scrolled now, in CSS pixels: the shelf and sessions keep it (D147).
    Scroll {
        x: i32,
        y: i32,
    },
    /// SponsorBlock: the segments of video `id` are asked for (see [`sponsorblock::Lookups`]).
    Segments {
        pack: Arc<sponsorblock::Pack>,
        id: String,
    },
    /// SponsorBlock: the agent skipped a segment of category `label`, from `start` to `end`
    /// seconds, for the ledger; or, `undone`, the user took that skip back with Undo.
    Skipped {
        label: String,
        start: f64,
        end: f64,
        undone: bool,
    },
    Nothing,
}

/// What the agent starts with in every frame of a new tab: the generic rules that need no class
/// or id, the same on every site (about 600 with the default lists). They apply before the page
/// is drawn, which an answer to `start` does not: a round trip to the app takes up to half a
/// second while a busy page loads. That answer then replaces them, for the site's exceptions,
/// or with nothing where Shield is paused.
pub fn start_data(shield: &Shield) -> String {
    // A host no rule names: its rules are the generic ones.
    let hide = shield.cosmetic("https://renegade.invalid/").hide;
    let walls = shield.walls();
    json!({
        "hide": hide,
        "heuristics": shield.heuristics(),
        "consent": shield.consent(),
        "walls": walls["phrases"],
        "gates": walls["gates"],
    })
    .to_string()
}

/// The `shield-core` pack's `heuristics.json`, checked: frame sizes, ad labels (all languages
/// together) and ad click servers, as the agent takes them. Pack data may come from the network
/// one day (the packs channel): what reaches a page's stylesheet is checked character by
/// character.
pub fn heuristics(text: &str) -> Result<Value, Error> {
    let pack: Value =
        serde_json::from_str(text).map_err(|_| Error::Pack("heuristics.json is not JSON"))?;
    let list = |key: &str| pack[key].as_array().map_or(&[][..], Vec::as_slice);
    let size = |v: &Value| v.as_u64().filter(|n| (1..=4000).contains(n));
    let sizes: Option<Vec<[u64; 2]>> = list("frameSizes")
        .iter()
        .map(|s| Some([size(&s[0])?, size(&s[1])?]))
        .collect();
    let sizes = sizes.ok_or(Error::Pack(
        "heuristics.json: a frame size is not two numbers",
    ))?;
    let empty = Map::new();
    let by_language = pack["labels"].as_object().unwrap_or(&empty).values();
    let labels: Option<Vec<&str>> = by_language
        .flat_map(|l| l.as_array().map_or(&[][..], Vec::as_slice))
        .map(|label| {
            let label = label.as_str()?.trim();
            let fits = !label.is_empty() && label.chars().count() <= 40;
            (fits && !label.chars().any(char::is_control)).then_some(label)
        })
        .collect();
    let labels = labels.ok_or(Error::Pack("heuristics.json: a label is not short text"))?;
    // Into `a[href*="…"]`: no quote, backslash or space can get there.
    let safe = |c: char| c.is_ascii_alphanumeric() || "._/-?=&%".contains(c);
    let clicks: Option<Vec<&str>> = list("clicks")
        .iter()
        .map(|c| {
            c.as_str()
                .filter(|c| (1..=200).contains(&c.len()) && c.chars().all(safe))
        })
        .collect();
    let clicks = clicks.ok_or(Error::Pack(
        "heuristics.json: a click server is not host/path",
    ))?;
    if sizes.len() > 100 || labels.len() > 500 || clicks.len() > 500 {
        return Err(Error::Pack("heuristics.json: too long"));
    }
    Ok(json!({ "frameSizes": sizes, "labels": labels, "clicks": clicks }))
}

/// What `message`, from the agent in a frame showing `frame_url` of a tab showing `page_url`,
/// comes to.
pub fn hear(shield: &Shield, page_url: &str, frame_url: &str, message: &str) -> Heard {
    let Ok(message) = serde_json::from_str::<Value>(message) else {
        return Heard::Nothing;
    };
    let paused = shield.is_paused_on(page_url);
    match message["t"].as_str() {
        Some("start") => {
            let rules = match paused || !is_http(frame_url) {
                true => Default::default(),
                false => shield.cosmetic(frame_url),
            };
            let on = !paused && is_http(frame_url);
            let (steps, probes, guard, sponsorblock) = match on {
                true => (
                    shield.steps(frame_url),
                    shield.probes(frame_url),
                    shield.guard(frame_url),
                    shield.sponsorblock(frame_url).map(|pack| pack.agent()),
                ),
                false => (json!([]), json!([]), Value::Null, None),
            };
            // Cookie Monster and the recipes' steps run wherever Shield does.
            let answer = json!({
                "hide": rules.hide,
                "procedural": rules.procedural,
                "generic": rules.generic,
                "consent": on,
                "steps": steps,
                // The verifier: where Shield acts, it checks the page still works.
                "verify": on,
                "probes": probes,
                // A video site's player guard (its pack recipe).
                "guard": guard,
                // SponsorBlock, where it knows the videos and the user has it on.
                "sponsorblock": sponsorblock,
            });
            Heard::Answer(answer.to_string())
        }
        Some("names") if !paused => {
            let classes = names(&message["classes"]);
            let ids = names(&message["ids"]);
            match shield.hide_generic(frame_url, &classes, &ids) {
                hide if hide.is_empty() => Heard::Nothing,
                hide => Heard::Answer(json!({ "hide": hide }).to_string()),
            }
        }
        Some("hidden") => {
            let count = |v: &Value| {
                v.as_u64()
                    .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
            };
            let rules = message["rules"].as_array().map_or(&[][..], Vec::as_slice);
            let rules = rules.iter().take(RULES_MAX).filter_map(|rule| {
                let selector = rule[0].as_str().filter(|s| s.len() <= RULE_MAX)?;
                Some((selector.to_owned(), count(&rule[1])))
            });
            Heard::Hidden(Hidden {
                elements: count(&message["elements"]),
                rules: rules.collect(),
                frames: count(&message["frames"]),
            })
        }
        Some("health") if !paused => Heard::Health(health(&message)),
        // Not Shield's: the user clicked or typed on the page (bounce tracking), paused or not.
        Some("touched") => Heard::Touched,
        // Not Shield's either: the page's scroll position, paused or not. A number the page
        // made up is only a place to scroll to; `as` saturates, and takes NaN to 0.
        Some("scroll") => Heard::Scroll {
            x: message["x"].as_f64().unwrap_or(0.0) as i32,
            y: message["y"].as_f64().unwrap_or(0.0) as i32,
        },
        Some("reinsert") if !paused => {
            let rule = message["rule"]
                .as_str()
                .filter(|r| !r.is_empty() && r.len() <= RULE_MAX);
            let scripts = message["scripts"].as_array().map_or(&[][..], Vec::as_slice);
            let scripts: Vec<String> = scripts
                .iter()
                .take(10)
                .filter_map(Value::as_str)
                .filter(|s| is_http(s) && s.len() <= 2048 && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .collect();
            match (rule, scripts.is_empty()) {
                (Some(rule), false) => Heard::Reinserted {
                    rule: rule.to_owned(),
                    scripts,
                },
                _ => Heard::Nothing,
            }
        }
        Some("segments") if !paused => {
            let id = message["id"]
                .as_str()
                .filter(|id| sponsorblock::is_video_id(id));
            match (shield.sponsorblock(frame_url), id) {
                (Some(pack), Some(id)) => Heard::Segments {
                    pack,
                    id: id.to_owned(),
                },
                _ => Heard::Nothing,
            }
        }
        Some("skipped") if !paused => {
            let pack = shield.sponsorblock(frame_url);
            let category = message["category"].as_str().unwrap_or_default();
            let label = pack.as_ref().and_then(|pack| pack.label(category));
            let (start, end) = (message["start"].as_f64(), message["end"].as_f64());
            match (label, start, end) {
                (Some(label), Some(start), Some(end))
                    if 0.0 <= start && start < end && end <= 86_400.0 =>
                {
                    Heard::Skipped {
                        label: label.to_owned(),
                        start,
                        end,
                        undone: message["undone"] == true,
                    }
                }
                _ => Heard::Nothing,
            }
        }
        Some("consent") => {
            let outcome = match message["outcome"].as_str() {
                Some("refused") => Outcome::Refused,
                Some("checked") => Outcome::Checked,
                Some("hidden") => Outcome::Hidden,
                Some("failed") => Outcome::Failed,
                _ => return Heard::Nothing,
            };
            let cmp = message["cmp"].as_str().unwrap_or_default();
            let cmp: String = cmp.chars().filter(|c| !c.is_control()).take(100).collect();
            Heard::Consent(Consent { cmp, outcome })
        }
        _ => Heard::Nothing,
    }
}

/// A `health` message, bounded: what a page says of itself is page content.
fn health(message: &Value) -> Health {
    let list = |key: &str| message[key].as_array().map_or(&[][..], Vec::as_slice);
    let text = |v: &Value, max: usize| {
        v.as_str()
            .filter(|s| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control))
            .map(str::to_owned)
    };
    let fixes = list("fixes")
        .iter()
        .take(20)
        .filter_map(|fix| match fix["fix"].as_str()? {
            "unhide" => Some(Fix::Unhid {
                rule: text(&fix["rule"], RULE_MAX)?,
                list: fix["kind"] == "list",
            }),
            "wall" => Some(Fix::Wall(text(&fix["sel"], 500))),
            "unlock" => Some(Fix::Unlocked),
            _ => None,
        });
    let identifier = |s: &String| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_$.".contains(c))
    };
    let missing = list("missing").iter().take(20).filter_map(|m| text(m, 100));
    Health {
        text: message["text"]
            .as_u64()
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
        fixes: fixes.collect(),
        missing: missing.filter(identifier).collect(),
        failed: list("failed")
            .iter()
            .take(20)
            .filter_map(|f| text(f, 600))
            .collect(),
        status: message["status"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| (100..600).contains(n))
            .unwrap_or(0),
        gist: message["gist"].as_str().map(gist).unwrap_or_default(),
    }
}

/// The page gist the agent read (D144), bounded: whitespace made single spaces, control
/// characters dropped, at most [`GIST_MAX`] characters, read no further than that.
fn gist(text: &str) -> String {
    let words = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()));
    let spaced = words.flat_map(|w| std::iter::once(' ').chain(w)).skip(1);
    spaced
        .take(GIST_MAX)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn names(value: &Value) -> Vec<&str> {
    let names = value.as_array().map_or(&[][..], Vec::as_slice).iter();
    let names = names
        .filter_map(Value::as_str)
        .filter(|n| n.len() <= NAME_MAX);
    names.take(NAMES_MAX).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shield() -> Shield {
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(
            "news.example##.promo-box\n\
             ##.ad-banner\n\
             ##.ad-banner > .label\n\
             ###sponsored\n\
             ##a[href^=\"https://ads.example/\"]\n\
             news.example#@#.ad-banner\n\
             news.example##.story:has-text(Sponsored)\n\
             news.example##body:style(overflow: auto !important)\n\
             @@||nohide.example^$generichide"
                .to_owned(),
            Default::default(),
        );
        Shield::new(adblock::Engine::new_with_filter_set(set), [])
    }

    const PAGE: &str = "https://news.example/a";

    fn answer(heard: Heard) -> Value {
        match heard {
            Heard::Answer(answer) => serde_json::from_str(&answer).unwrap(),
            other => panic!("no answer: {other:?}"),
        }
    }

    #[test]
    fn a_frame_gets_its_rules_and_the_generic_ones_its_names_call_for() {
        let shield = shield();
        let start = r#"{"t":"start"}"#;
        let started = answer(hear(&shield, PAGE, "https://other.example/", start));
        assert_eq!(started["generic"], true);
        // Rules that need no class or id come at once; the site's own only on the site.
        assert_eq!(
            started["hide"],
            json!(["a[href^=\"https://ads.example/\"]"])
        );
        // A new tab starts with those.
        let data: Value = serde_json::from_str(&start_data(&shield)).unwrap();
        assert_eq!(data["hide"], started["hide"]);
        let own = answer(hear(&shield, PAGE, PAGE, start));
        let own = own["hide"].as_array().unwrap();
        assert!(own.contains(&json!(".promo-box")));
        // Generic rules for the names the page uses, never for one it does not.
        let names = r#"{"t":"names","classes":["ad-banner","story"],"ids":["sponsored"]}"#;
        let generic = answer(hear(&shield, PAGE, "https://other.example/", names));
        let mut hide: Vec<&str> = generic["hide"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap())
            .collect();
        hide.sort();
        assert_eq!(hide, ["#sponsored", ".ad-banner", ".ad-banner > .label"]);
        // The site's exception keeps that very rule off there.
        let generic = answer(hear(&shield, PAGE, PAGE, names));
        let generic = generic["hide"].as_array().unwrap();
        assert!(!generic.contains(&json!(".ad-banner")));
        assert!(generic.contains(&json!(".ad-banner > .label")));
        let none = r#"{"t":"names","classes":["story"],"ids":[]}"#;
        assert_eq!(hear(&shield, PAGE, PAGE, none), Heard::Nothing);
        // `$generichide`: no generic rules asked for.
        let nohide = answer(hear(
            &shield,
            "https://nohide.example/",
            "https://nohide.example/",
            start,
        ));
        assert_eq!(nohide["generic"], false);
    }

    #[test]
    fn a_paused_page_or_site_hides_nothing() {
        let shield = shield();
        let start = r#"{"t":"start"}"#;
        let names = r#"{"t":"names","classes":["ad-banner"],"ids":[]}"#;
        shield.set_paused("news.example", true);
        assert_eq!(
            answer(hear(&shield, PAGE, PAGE, start)),
            json!({ "hide": [], "procedural": [], "generic": false, "consent": false, "steps": [], "verify": false, "probes": [], "guard": null, "sponsorblock": null })
        );
        assert_eq!(
            hear(&shield, PAGE, "https://other.example/", names),
            Heard::Nothing
        );
        shield.set_paused("news.example", false);
        shield.set_page_paused(PAGE, true);
        assert_eq!(answer(hear(&shield, PAGE, PAGE, start))["generic"], false);
        // Another page of the site, or the same with another fragment.
        assert_eq!(
            answer(hear(&shield, "https://news.example/b", PAGE, start))["generic"],
            true
        );
        assert_eq!(
            answer(hear(&shield, "https://news.example/a#top", PAGE, start))["generic"],
            false
        );
        shield.set_page_paused(PAGE, false);
        assert_eq!(answer(hear(&shield, PAGE, PAGE, start))["generic"], true);
    }

    #[test]
    fn a_scroll_position_is_heard_paused_or_not_and_kept_in_range() {
        let shield = shield();
        let heard = |m: &str| hear(&shield, PAGE, PAGE, m);
        assert_eq!(
            heard(r#"{"t":"scroll","x":-12.6,"y":2400}"#),
            Heard::Scroll { x: -12, y: 2400 }
        );
        shield.set_paused("news.example", true);
        assert_eq!(
            heard(r#"{"t":"scroll","x":"left","y":1e99}"#),
            Heard::Scroll { x: 0, y: i32::MAX }
        );
    }

    #[test]
    fn what_a_frame_hid_is_read_with_care() {
        let shield = shield();
        let long = "x".repeat(RULE_MAX + 1);
        let said = json!({ "t": "hidden", "elements": 3, "rules": [[".ad", 2], ["#x", 1], [long, 1], [7, 1]] });
        let stopped =
            json!({ "t": "hidden", "elements": 1, "frames": 2, "rules": [["iframe.ad", 1]] });
        match hear(&shield, PAGE, PAGE, &stopped.to_string()) {
            Heard::Hidden(hidden) => assert_eq!(hidden.frames, 2),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            hear(&shield, PAGE, PAGE, &said.to_string()),
            Heard::Hidden(Hidden {
                elements: 3,
                rules: vec![(".ad".into(), 2), ("#x".into(), 1)],
                frames: 0,
            })
        );
        assert_eq!(hear(&shield, PAGE, PAGE, "not json"), Heard::Nothing);
        assert_eq!(
            hear(&shield, PAGE, PAGE, r#"{"t":"other"}"#),
            Heard::Nothing
        );
        // A frame that is not a web page gets nothing to hide.
        let start = answer(hear(&shield, PAGE, "about:blank", r#"{"t":"start"}"#));
        assert_eq!(
            start,
            json!({ "hide": [], "procedural": [], "generic": false, "consent": false, "steps": [], "verify": false, "probes": [], "guard": null, "sponsorblock": null })
        );
    }

    #[test]
    fn a_site_gets_its_procedural_rules_as_adblock_parses_them() {
        let shield = shield();
        let own = answer(hear(&shield, PAGE, PAGE, r#"{"t":"start"}"#));
        assert_eq!(
            own["procedural"],
            json!([
                { "selector": [{ "type": "css-selector", "arg": ".story" }, { "type": "has-text", "arg": "Sponsored" }] },
                {
                    "selector": [{ "type": "css-selector", "arg": "body" }],
                    "action": { "type": "style", "arg": "overflow: auto !important" }
                },
            ])
        );
        // Not as a selector no browser can match.
        let hide = own["hide"].as_array().unwrap();
        assert!(
            hide.iter()
                .all(|s| !s.as_str().unwrap().contains(":has-text"))
        );
        let other = answer(hear(
            &shield,
            PAGE,
            "https://other.example/",
            r#"{"t":"start"}"#,
        ));
        assert_eq!(other["procedural"], json!([]));
    }

    #[test]
    fn youtube_gets_the_interruptions_toast_rule_and_no_other_toast_is_named() {
        let pack: Value =
            serde_json::from_str(include_str!("../../../packs/sites/youtube.json")).unwrap();
        let filters = pack["filters"].as_array().unwrap().iter();
        let filters: Vec<&str> = filters.map(|f| f.as_str().unwrap()).collect();
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(
            filters.join(
                "
",
            ),
            Default::default(),
        );
        let shield = Shield::new(adblock::Engine::new_with_filter_set(set), []);
        let watch = "https://www.youtube.com/watch?v=x";
        let own = answer(hear(&shield, watch, watch, r#"{"t":"start"}"#));
        let toasts: Vec<&Value> = own["procedural"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                r.to_string().contains("snackbar") || r.to_string().contains("notification")
            })
            .collect();
        assert_eq!(toasts.len(), 2, "{own}");
        for rule in toasts {
            assert_eq!(rule["selector"][1]["type"], "has-text", "{rule}");
            assert_eq!(rule["selector"][1]["arg"], "Experiencing interruptions?");
        }
    }

    #[test]
    fn the_heuristics_are_checked_before_a_page_gets_them() {
        let shipped = heuristics(include_str!("../../../packs/shield-core/heuristics.json"));
        let shipped = shipped.unwrap();
        assert!(
            shipped["frameSizes"]
                .as_array()
                .unwrap()
                .contains(&json!([300, 250]))
        );
        let labels = shipped["labels"].as_array().unwrap();
        assert!(labels.contains(&json!("Advertisement")) && labels.contains(&json!("Anzeige")));
        assert!(shipped["clicks"].as_array().unwrap().len() > 10);
        // What a page's stylesheet would get, character by character.
        let bad = [
            r#"{"frameSizes": [[0, 250]]}"#,
            r#"{"frameSizes": [[300]]}"#,
            r#"{"labels": {"en": [""]}}"#,
            r#"{"labels": {"en": ["Ad\nvert"]}}"#,
            r#"{"clicks": ["ads.example/c\"]{}body{display:none"]}"#,
            r#"{"clicks": ["ads.example/c x"]}"#,
            "not json",
        ];
        for text in bad {
            assert!(heuristics(text).is_err(), "{text}");
        }
        let shield = shield();
        shield.set_heuristics(json!({ "frameSizes": [[300, 250]], "labels": [], "clicks": [] }));
        let data: Value = serde_json::from_str(&start_data(&shield)).unwrap();
        assert_eq!(data["heuristics"]["frameSizes"], json!([[300, 250]]));
    }

    #[test]
    fn what_a_page_says_of_its_health_is_read_with_care() {
        let shield = shield();
        let long = "x".repeat(RULE_MAX + 1);
        let said = json!({
            "t": "health", "text": 1234,
            "fixes": [
                { "fix": "unhide", "rule": ".a", "kind": "list" },
                { "fix": "unhide", "rule": "heuristic: x", "kind": "heuristic" },
                { "fix": "unhide", "rule": long },
                { "fix": "wall", "sel": null },
                { "fix": "unlock" },
                { "fix": "accept-cookies" },
            ],
            "missing": ["ga", "googletag.cmd", "a b", "x\ny"],
            "failed": ["min-text article"],
            "status": 404,
        });
        assert_eq!(
            hear(&shield, PAGE, PAGE, &said.to_string()),
            Heard::Health(Health {
                text: 1234,
                fixes: vec![
                    Fix::Unhid {
                        rule: ".a".into(),
                        list: true
                    },
                    Fix::Unhid {
                        rule: "heuristic: x".into(),
                        list: false
                    },
                    Fix::Wall(None),
                    Fix::Unlocked,
                ],
                missing: vec!["ga".into(), "googletag.cmd".into()],
                failed: vec!["min-text article".into()],
                status: 404,
                gist: String::new(),
            })
        );
        // The page gist: single spaces, no control characters, cut at its length.
        let said = json!({ "t": "health", "gist": "  A\tharbour\n\n story\u{7}. " });
        let Heard::Health(health) = hear(&shield, PAGE, PAGE, &said.to_string()) else {
            panic!("not heard");
        };
        assert_eq!(health.gist, "A harbour story.");
        let said = json!({ "t": "health", "gist": "word ".repeat(GIST_MAX) });
        let Heard::Health(health) = hear(&shield, PAGE, PAGE, &said.to_string()) else {
            panic!("not heard");
        };
        assert_eq!(
            health.gist.chars().count(),
            GIST_MAX - 1,
            "cut, then trimmed"
        );
        let said = json!({ "t": "health", "gist": 42 }).to_string();
        let Heard::Health(health) = hear(&shield, PAGE, PAGE, &said) else {
            panic!("not heard");
        };
        assert_eq!(health.gist, "");
        // A status no HTTP answer has is unknown.
        let odd = json!({ "t": "health", "status": 70000 }).to_string();
        let Heard::Health(odd) = hear(&shield, PAGE, PAGE, &odd) else {
            panic!("not heard");
        };
        assert_eq!(odd.status, 0);
        shield.set_paused("news.example", true);
        assert_eq!(hear(&shield, PAGE, PAGE, &said.to_string()), Heard::Nothing);
    }

    #[test]
    fn a_script_that_put_an_element_back_is_heard_with_care() {
        let shield = shield();
        let said = |message: Value| hear(&shield, PAGE, PAGE, &message.to_string());
        let scripts = json!([
            "https://cdn.ads.example/tag.js",
            "javascript:void(0)",
            "https://x.example/a\nb.js"
        ]);
        assert_eq!(
            said(json!({ "t": "reinsert", "rule": ".ad", "scripts": scripts })),
            Heard::Reinserted {
                rule: ".ad".into(),
                scripts: vec!["https://cdn.ads.example/tag.js".into()]
            }
        );
        assert_eq!(
            said(json!({ "t": "reinsert", "rule": ".ad", "scripts": ["data:x"] })),
            Heard::Nothing
        );
        assert_eq!(
            said(json!({ "t": "reinsert", "rule": "", "scripts": ["https://a.example/"] })),
            Heard::Nothing
        );
        shield.set_paused("news.example", true);
        assert_eq!(
            said(
                json!({ "t": "reinsert", "rule": ".ad", "scripts": ["https://cdn.ads.example/tag.js"] })
            ),
            Heard::Nothing
        );
    }

    #[test]
    fn what_a_frame_says_of_its_cookie_banner_is_read_with_care() {
        let shield = shield();
        let said = |message: Value| hear(&shield, PAGE, PAGE, &message.to_string());
        assert_eq!(
            said(json!({ "t": "consent", "cmp": "Didomi", "outcome": "refused" })),
            Heard::Consent(Consent {
                cmp: "Didomi".into(),
                outcome: Outcome::Refused
            })
        );
        let long = format!("x\n{}", "y".repeat(200));
        let Heard::Consent(consent) =
            said(json!({ "t": "consent", "cmp": long, "outcome": "hidden" }))
        else {
            panic!("not heard")
        };
        assert_eq!(consent.cmp.len(), 100);
        assert!(!consent.cmp.contains('\n'));
        // "accepted" is not a thing Cookie Monster does.
        assert_eq!(
            said(json!({ "t": "consent", "cmp": "x", "outcome": "accepted" })),
            Heard::Nothing
        );
        // Cookie Monster runs where Shield does.
        assert_eq!(
            answer(hear(&shield, PAGE, PAGE, r#"{"t":"start"}"#))["consent"],
            true
        );
        shield.set_paused("news.example", true);
        assert_eq!(
            answer(hear(&shield, PAGE, PAGE, r#"{"t":"start"}"#))["consent"],
            false
        );
    }

    #[test]
    fn sponsorblock_only_where_it_knows_the_videos_and_is_on() {
        let shield = shield();
        let pack = sponsorblock::pack(include_str!("../../../packs/shield-core/sponsorblock.json"))
            .unwrap();
        let watch = "https://www.youtube.com/watch?v=rnGdTest001";
        let start = r#"{"t":"start"}"#;
        let ask = r#"{"t":"segments","id":"rnGdTest001"}"#;
        // Off until the app gives the pack.
        assert_eq!(
            answer(hear(&shield, watch, watch, start))["sponsorblock"],
            Value::Null
        );
        assert_eq!(hear(&shield, watch, watch, ask), Heard::Nothing);
        shield.set_sponsorblock(pack);
        let started = answer(hear(&shield, watch, watch, start));
        assert_eq!(started["sponsorblock"]["player"], ".html5-video-player");
        assert_eq!(started["sponsorblock"]["categories"][0]["skip"], true);
        // Not on a site it does not know, and only an id is looked up.
        let other = answer(hear(&shield, PAGE, PAGE, start));
        assert_eq!(other["sponsorblock"], Value::Null);
        assert_eq!(hear(&shield, PAGE, PAGE, ask), Heard::Nothing);
        match hear(&shield, watch, watch, ask) {
            Heard::Segments { id, .. } => assert_eq!(id, "rnGdTest001"),
            other => panic!("{other:?}"),
        }
        let odd = r#"{"t":"segments","id":"../../x?y=z"}"#;
        assert_eq!(hear(&shield, watch, watch, odd), Heard::Nothing);
        // A skip, for the ledger: a category of the pack, times that make sense.
        let skipped = json!({ "t": "skipped", "category": "sponsor", "start": 62.25, "end": 105 });
        assert_eq!(
            hear(&shield, watch, watch, &skipped.to_string()),
            Heard::Skipped {
                label: "Sponsor".into(),
                start: 62.25,
                end: 105.0,
                undone: false
            }
        );
        // Undo takes it back.
        let undone = json!({ "t": "skipped", "category": "sponsor", "start": 62.25, "end": 105, "undone": true });
        assert!(matches!(
            hear(&shield, watch, watch, &undone.to_string()),
            Heard::Skipped { undone: true, .. }
        ));
        for odd in [
            json!({ "t": "skipped", "category": "<b>", "start": 1, "end": 2 }),
            json!({ "t": "skipped", "category": "sponsor", "start": 5, "end": 2 }),
            json!({ "t": "skipped", "category": "sponsor", "start": "1", "end": 2 }),
        ] {
            assert_eq!(
                hear(&shield, watch, watch, &odd.to_string()),
                Heard::Nothing
            );
        }
        // Marked only: nothing skips by itself. Paused on the site, or off: nothing at all.
        shield.set_sponsor_mode(sponsorblock::Mode::Mark);
        let marked = answer(hear(&shield, watch, watch, start));
        assert_eq!(marked["sponsorblock"]["categories"][0]["skip"], false);
        shield.set_paused("youtube.com", true);
        assert_eq!(
            answer(hear(&shield, watch, watch, start))["sponsorblock"],
            Value::Null
        );
        assert_eq!(hear(&shield, watch, watch, ask), Heard::Nothing);
        shield.set_paused("youtube.com", false);
        shield.set_sponsor_mode(sponsorblock::Mode::Off);
        assert_eq!(
            answer(hear(&shield, watch, watch, start))["sponsorblock"],
            Value::Null
        );
        assert_eq!(hear(&shield, watch, watch, ask), Heard::Nothing);
    }
}
