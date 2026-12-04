//! Truth mode and the identity card (docs/specs/personas.md, "Truth mode", "What the user
//! sees"; D47).
//!
//! Truth mode is per persona and site, remembered, and only ever set by the user. Its scope is
//! `hardware` (identity layers 1 and 2 stand aside: the real core count, the real canvas, card
//! and devices), `location` (the geolocation prompt's real answer, when that is built) or
//! `everything`. The sites where Renegade offers it on a first visit are the identity pack's
//! `truth.json`; the offer is a line on the card, never truth mode itself.
//!
//! Where it applies is worked out in two processes: the engine's overrides function, in the
//! browser process, asks [`told_truth`]; the page script, in each frame's renderer, reads the
//! page state every renderer is given ([`page_state`]). Both name a persona's site by its truth
//! tag ([`renegade_personas::SiteIdentity::truth_tag`]), which tells neither.

use renegade_personas::{Devices, Persona, SiteIdentity};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{OnceLock, PoisonError, RwLock},
};

/// Truth mode's scopes, mildest first.
pub(crate) const SCOPES: [&str; 3] = ["hardware", "location", "everything"];

/// Whether a scope has the device told as it is.
pub(crate) fn hardware(scope: &str) -> bool {
    matches!(scope, "hardware" | "everything")
}

/// Whether a scope has the location told as it is.
pub(crate) fn located(scope: &str) -> bool {
    matches!(scope, "location" | "everything")
}

/// For the browser process: the truth tags of the sites whose device is told as it is, and of
/// those whose location is.
static TRUTH: RwLock<(Vec<String>, Vec<String>)> = RwLock::new((Vec::new(), Vec::new()));

pub(crate) fn set_truth(hardware: Vec<String>, located: Vec<String>) {
    *TRUTH.write().unwrap_or_else(PoisonError::into_inner) = (hardware, located);
}

/// In the browser process: whether `told`'s site is told the real device.
pub(crate) fn told_truth(told: &SiteIdentity) -> bool {
    let tag = told.truth_tag();
    let truth = TRUTH.read().unwrap_or_else(PoisonError::into_inner);
    truth.0.contains(&tag)
}

/// In the browser process: whether `told`'s site is told the real location.
pub(crate) fn told_location(told: &SiteIdentity) -> bool {
    let tag = told.truth_tag();
    let truth = TRUTH.read().unwrap_or_else(PoisonError::into_inner);
    truth.1.contains(&tag)
}

/// The page state every renderer is given: Shield's (`shield`, a JSON object or empty) with the
/// truth tags in `truth`. Empty where there is neither.
pub(crate) fn page_state(shield: &str, truth: &[String]) -> String {
    let mut state = serde_json::from_str::<Value>(shield).unwrap_or_else(|_| json!({}));
    if !truth.is_empty() {
        state["truth"] = json!(truth);
    }
    match state.as_object().is_some_and(|o| !o.is_empty()) {
        true => state.to_string(),
        false => String::new(),
    }
}

/// In a renderer: whether the page state has `told` stand aside for its site.
pub(crate) fn state_truth(state: &str, told: &SiteIdentity) -> bool {
    let Ok(state) = serde_json::from_str::<Value>(state) else {
        return false;
    };
    let tag = told.truth_tag();
    state["truth"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|t| t.as_str() == Some(&tag)))
}

/// The sites where truth mode is offered on a first visit: the identity pack's `truth.json`.
pub(crate) fn offered(site: &str) -> bool {
    static OFFERS: OnceLock<HashSet<String>> = OnceLock::new();
    // ponytail: the identity pack's seed copy, like its other files.
    let offers = OFFERS.get_or_init(|| {
        let json = include_str!("../../../packs/identity/truth.json");
        serde_json::from_str::<Value>(json)
            .ok()
            .and_then(|v| {
                let sites = v["offer"].as_array()?.iter();
                Some(
                    sites
                        .filter_map(|s| s.as_str().map(str::to_owned))
                        .collect(),
                )
            })
            .unwrap_or_default()
    });
    offers.contains(site)
}

/// The identity card of `persona` on `site`: who the site is told it meets, on what device, and
/// truth mode (`truth`, its scope, if on).
pub(crate) fn card(
    persona: &Persona,
    site: &str,
    truth: Option<&str>,
    devices: &Devices,
    real_cores: u32,
) -> Option<Value> {
    let told = SiteIdentity::new(&persona.carried(), site)?;
    let real = truth.is_some_and(hardware);
    let cores = match real {
        true => real_cores,
        false => told.cores(devices, real_cores),
    };
    let gpu = (!real)
        .then(|| told.gpu(devices).map(|g| g.renderer.clone()))
        .flatten();
    Some(json!({
        "site": site,
        "character": persona.character.name,
        "home": persona.character.home.name,
        // ponytail: Windows only until M11; the user agent is never changed (D45).
        "browser": "Chrome on Windows",
        "cores": cores,
        "gpu": gpu,
        "truth": truth,
        "offer": truth.is_none() && offered(site),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn persona() -> Persona {
        let pack = renegade_personas::IdentityPack::from_json(include_str!(
            "../../../packs/identity/characters.json"
        ))
        .unwrap();
        Persona::new(&pack, None, false, &[]).unwrap()
    }

    #[test]
    fn truth_tags_travel_with_shields_page_state_and_are_read_back() {
        let persona = persona();
        let told = |site| SiteIdentity::new(&persona.carried(), site).unwrap();
        let tag = told("speedtest.net").truth_tag();
        assert_eq!(page_state("", &[]), "");
        let shield = r#"{"sites":["news.example"],"pages":[]}"#;
        assert_eq!(
            page_state(shield, &[]),
            json!({"sites": ["news.example"], "pages": []}).to_string()
        );
        let state = page_state(shield, std::slice::from_ref(&tag));
        assert!(state.contains("news.example"), "Shield's state is kept");
        assert!(state_truth(&state, &told("speedtest.net")));
        assert!(!state_truth(&state, &told("example.com")));
        assert!(!state_truth("", &told("speedtest.net")));
        assert!(state_truth(&page_state("", &[tag]), &told("speedtest.net")));
        assert!(hardware("everything") && hardware("hardware") && !hardware("location"));
    }

    #[test]
    fn the_card_says_what_a_site_is_told_and_the_real_device_in_truth_mode() {
        let persona = persona();
        let devices =
            Devices::from_json(include_str!("../../../packs/identity/devices.json")).unwrap();
        let card = card(&persona, "example.com", None, &devices, 6).unwrap();
        assert_eq!(card["character"], persona.character.name);
        assert!(
            card["cores"].as_u64().unwrap() >= 8,
            "a bucket, never fewer than 6"
        );
        assert!(card["gpu"].as_str().unwrap().starts_with("ANGLE ("));
        assert_eq!(card["offer"], false);
        let truthful = super::card(&persona, "example.com", Some("hardware"), &devices, 6).unwrap();
        assert_eq!(
            (truthful["cores"].as_u64(), &truthful["gpu"]),
            (Some(6), &Value::Null)
        );
        let located = super::card(&persona, "example.com", Some("location"), &devices, 6).unwrap();
        assert_eq!(
            located["cores"], card["cores"],
            "location only: the device is still made up"
        );
        let offer = super::card(&persona, "speedtest.net", None, &devices, 6).unwrap();
        assert_eq!(offer["offer"], true);
    }
}
