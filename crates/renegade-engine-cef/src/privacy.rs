//! Tracking protection that is the engine's own (docs/specs/shield.md, "Tracking protection"):
//! Chromium preferences on the tabs' request context and features off, and a copied link
//! without its tracking parameters. Checked on a page of our own in M2 (S2, "Found
//! in M2").

use super::{DELEGATE, bool_value, set_preference};
use cef::*;
use renegade_engine::{Request, ResourceKind, Verdict};

/// A preference value.
pub enum Pref {
    Bool(bool),
    Int(i32),
}

/// Preferences of the tabs' request context. WebRTC keeps Chromium's own policy, which hides a
/// host's addresses behind mDNS names (found in M2): `default_public_interface_only` gave no
/// candidate without a STUN server, so two peers on one machine could not connect (rule 8), and
/// `default_public_and_private_interfaces` dropped the mDNS names and showed the addresses.
pub const TAB_PREFS: &[(&str, Pref)] = &[
    // Third-party cookies: blocked (1, "block third-party cookies"). Chromium's own blocking, so
    // a frame may still ask for access with the Storage Access API, and the user decides;
    // storage stays partitioned per top-level site, Chromium's default. A request Shield
    // changes is not covered (CEF hands it its cookies): Shield decides those (`Rewrite`).
    ("profile.cookie_controls_mode", Pref::Int(1)),
    // `DNT: 1` and `navigator.doNotTrack`. (`Sec-GPC` is Shield's, per request.)
    ("enable_do_not_track", Pref::Bool(true)),
    // Hyperlink auditing: `<a ping>` sends nothing.
    ("enable_a_ping", Pref::Bool(false)),
    // Chromium's own history (`History` in the profile): Renegade keeps its own (renegade-nav).
    ("history.saving_disabled", Pref::Bool(true)),
];

/// Chromium features off: the ad-tech browser APIs, Protected Audience (interest groups, ad
/// auctions, the frames they show ads in) and Attribution Reporting, with their reporting
/// helpers. Their preferences (`privacy_sandbox.m1.*`) are accepted and ignored here (found in
/// M2: `joinAdInterestGroup` still joined). The Topics API is gone from the engine already.
pub const FEATURES_OFF: &[&str] = &[
    "InterestGroupStorage",
    "Fledge",
    "AdInterestGroupAPI",
    "FencedFrames",
    "AttributionReporting",
    "AttributionReportingCrossAppWeb",
    "ConversionMeasurement",
    "PrivateAggregationApi",
    "SharedStorageAPI",
    "PrivacySandboxAdsAPIsOverride",
];

pub fn apply(context: &RequestContext) {
    for (name, value) in TAB_PREFS {
        let value = match value {
            Pref::Bool(b) => bool_value(*b),
            Pref::Int(i) => value_create().filter(|v| v.set_int(*i) != 0),
        };
        set_preference(context, name, value);
    }
}

/// "Copy link address": the link as Shield would load it, without its tracking parameters or a
/// redirect tracker in front. `None`: nothing to change, the engine copies the link itself.
pub fn clean_link(link: &str, page: &str) -> Option<String> {
    let delegate = DELEGATE.get()?;
    let asked = Request {
        url: link.to_owned(),
        method: "GET".into(),
        source: page.to_owned(),
        page: page.to_owned(),
        kind: ResourceKind::MainFrame,
        ..Request::default()
    };
    match delegate.on_request(&asked) {
        Verdict::Rewrite(rewrite) => rewrite.url,
        _ => None,
    }
}
