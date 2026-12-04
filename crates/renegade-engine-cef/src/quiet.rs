//! Chromium's own traffic, off (ARCHITECTURE §12, AGENTS rule 10). What a page loads is never
//! touched: these stop the requests Chromium makes by itself, to Google, a Cast device or anyone
//! else. Each was seen in an idle capture (`tests/platform/idle-capture.ps1`) and is gone with
//! what is here.

/// Switches for the browser process, as `(name, value)`; an empty value is a plain switch.
pub const SWITCHES: &[(&str, &str)] = &[
    // Chromium's switch for its background requests: Safe Browsing list updates, variations,
    // the translate language list and more. (Extension updates too: M9 must give extensions an
    // update path of its own.)
    ("disable-background-networking", ""),
    // The component updater: its update checks (CRLSets, Widevine, the on-device AI model and the
    // rest, O3) go to a closed port on this machine instead of to Google. Components still
    // register, so each loads what is already on disk: the CRLSet the `crlset` pack puts there
    // (D150, S10). `--disable-component-update` would stop that registration too.
    ("component-updater", "url-source=http://127.0.0.1:9/"),
    // Reports about failed requests to Google's own sites.
    ("disable-domain-reliability", ""),
];

/// Features turned off, added to any `--disable-features` given on the command line.
pub const FEATURES_OFF: &[&str] = &[
    // Cast discovery: mDNS and SSDP on the local network, connections to Cast devices.
    "MediaRouter",
    "DialMediaRouteProvider",
    "CastMediaRouteProvider",
    // Google's "AI mode" eligibility check (www.google.com/async/folae) at start.
    "AimServerEligibilityEnabled",
    "AimServerRequestOnStartupEnabled",
    // A connection to the default search engine (Google) at start.
    "PreconnectToSearch",
    // Google's network time service.
    "NetworkTimeServiceQuerying",
    // Hints about the pages being visited, fetched from Google.
    "OptimizationHints",
    // The translate ranker model, fetched from Google.
    "TranslateRankerEnforcement",
    "TranslateRankerQuery",
    // Form signatures sent to Google to predict field types.
    "AutofillServerCommunication",
];

/// Profile preferences turned off, on every request context: requests Chromium would make, and
/// its own prompts where Renegade has its own. Each name is one CEF 156 knows (D90).
pub const PREFS_OFF: &[&str] = &[
    // Safe Browsing lookups; Shield's local lists replace it (ARCHITECTURE §12).
    "safebrowsing.enabled",
    // Translation sends the page to Google; the local AI will translate (M7).
    "translate.enabled",
    // Chromium's password manager: its save bubble, its fill and its leak check (which sends
    // hashed logins to Google). The vault is the only asker (D90).
    "credentials_enable_service",
    "profile.password_manager_leak_detection",
    // Chromium's address and card autofill, with their save bubbles: the vault's identities fill
    // addresses; cards wait for the vault's own (D90).
    "autofill.profile_enabled",
    "autofill.credit_card_enabled",
];

/// Chromium's Secure DNS mode (a browser-wide preference): `automatic` upgrades lookups to
/// DNS-over-HTTPS when the resolver Windows uses offers it.
pub fn secure_dns_mode(on: bool) -> &'static str {
    if on { "automatic" } else { "off" }
}

/// The `--disable-features` value: `existing` (from the command line) with ours added, each once:
/// these, and the ad-tech APIs (`privacy`).
pub fn disable_features(existing: &str) -> String {
    let mut all: Vec<&str> = existing
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .collect();
    for feature in FEATURES_OFF.iter().chain(super::privacy::FEATURES_OFF) {
        if !all.contains(feature) {
            all.push(feature);
        }
    }
    all.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_features_are_added_to_the_command_lines() {
        let ours = disable_features("");
        let both = FEATURES_OFF.len() + super::super::privacy::FEATURES_OFF.len();
        assert_eq!(ours.split(',').count(), both);
        assert!(ours.contains("InterestGroupStorage"));
        assert!(ours.contains("MediaRouter") && ours.contains("PreconnectToSearch"));
        // A feature given on the command line stays, and none is listed twice.
        let merged = disable_features("CalculateNativeWinOcclusion, MediaRouter,");
        assert!(merged.starts_with("CalculateNativeWinOcclusion,MediaRouter,"));
        assert_eq!(merged.matches("MediaRouter").count(), 1);
        assert_eq!(merged.split(',').count(), both + 1);
    }

    #[test]
    fn the_switches_say_what_they_mean() {
        let switch = |name: &str| SWITCHES.iter().find(|(n, _)| *n == name).map(|(_, v)| *v);
        // Components must register for the CRLSet on disk to load (D150).
        assert_eq!(switch("disable-component-update"), None);
        assert_eq!(switch("disable-background-networking"), Some(""));
        // Component update checks may only go to this machine.
        let source = switch("component-updater").unwrap();
        assert!(source.starts_with("url-source=http://127.0.0.1:"));
        assert!(PREFS_OFF.contains(&"safebrowsing.enabled"));
        // One password asker: the vault's (D90).
        assert!(PREFS_OFF.contains(&"credentials_enable_service"));
        assert!(PREFS_OFF.contains(&"autofill.profile_enabled"));
        assert_eq!(secure_dns_mode(true), "automatic");
        assert_eq!(secure_dns_mode(false), "off");
    }
}
