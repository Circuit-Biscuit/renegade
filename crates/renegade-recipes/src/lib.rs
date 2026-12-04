//! Recipes (docs/specs/recipes.md): small declarative documents that say how to fix one site,
//! kept and loaded whenever that site loads. This crate holds their format, the validator every
//! recipe passes before it is stored or applied (a trust boundary: an AI or a web page may have
//! written it, rule 9 and D5), and the compiler that merges a site's recipes and splits them by
//! pipeline station. The store is `renegade-store`'s; Shield applies the result.
#![forbid(unsafe_code)]

mod compile;
mod forge;
mod model;
mod reforge;
mod validate;

pub use compile::{Compiled, SiteSteps, compile, url_matches};
pub use forge::{fingerprint, outline};
pub use model::from_model;
pub use reforge::{Field, Fields, Layout, Nav, Player, Rebuilt, Reforge, extract, render};
pub use validate::{Limits, validate};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// The recipe was refused, and why: shown to the user who imported it.
    #[error("{0}")]
    Invalid(String),
    #[error("recipe-limits.json: {0}")]
    Limits(&'static str),
}

/// Who wrote a recipe. Recipes of one site merge in this order, each later one over the
/// earlier ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Maintainers, in a signed pack: the full vocabulary, scripts included.
    Pack,
    /// Shield's layer 3, mechanically.
    Auto,
    /// The verifier, mechanically.
    Verifier,
    /// The AI, at the user's request.
    Forge,
    /// The user: imported, or written in the recipe editor.
    User,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Origin::Pack => "pack",
            Origin::Auto => "auto",
            Origin::Verifier => "verifier",
            Origin::Forge => "forge",
            Origin::User => "user",
        }
    }
}

/// What a recipe is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    Ads,
    Trackers,
    Cookies,
    Sponsored,
    Breakage,
}

/// A recipe, as JSON has it. Unknown fields are an error: anything not here cannot be said.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// `<origin>:<site>:<version>`.
    pub id: String,
    /// The registrable domain the recipe is scoped to.
    pub site: String,
    /// Narrower URL patterns within the site (`*://*.example.com/news/*`); none: the whole site.
    #[serde(default, rename = "match", skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<String>,
    pub origin: Origin,
    pub version: u32,
    /// `YYYY-MM-DD`.
    pub created: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub purpose: Vec<Purpose>,
    /// uBlock Origin filter syntax: network rules, cosmetic rules, scriptlets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<String>,
    /// Fields to remove from JSON responses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prune: Vec<Prune>,
    /// URL patterns of the site's documents (pages and frames) that Shield loads at their
    /// address as asked: no tracking parameters taken off, no redirect tracker skipped (D38).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<String>,
    /// Page actions, in order, run by the page agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// Storage the site counts or gates with, cleared before load.
    #[serde(default, skip_serializing_if = "Forget::is_empty")]
    pub forget: Forget,
    #[serde(default, skip_serializing_if = "Headers::is_empty")]
    pub headers: Headers,
    /// The verifier's extra checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<Probe>,
    #[serde(default, skip_serializing_if = "Fingerprint::is_empty")]
    pub fingerprint: Fingerprint,
    /// Layer 5's extractor: where the page's parts are, for a rebuilt view of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reforge: Option<Reforge>,
    /// The account label for the persona switcher: pack recipes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// JavaScript: pack recipes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    /// The player guard (docs/specs/shield.md, YouTube): pack recipes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<Guard>,
}

/// Where the page agent's player guard looks, for a video site's own ads: while `player`
/// matches `ad` (it shows an ad), the `video` in it is muted and run to its end, and a `skip`
/// button is pressed when one shows; after the ad, the sound comes back. A `wall` element (an
/// ad-blocker dialog, hidden by a rule) that paused the video has it play again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    pub player: String,
    pub ad: String,
    pub video: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skip: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall: Option<String>,
}

/// JSON fields to remove from the responses at `url`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prune {
    pub url: String,
    pub paths: Vec<String>,
}

/// A page action. `do` is the verb; which other fields it takes depends on it (the validator
/// says). Every step may be `optional` (nothing matching is no failure) and carry `when` (run
/// only if that selector matches).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(rename = "do")]
    pub verb: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sel: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<u32>,
    /// An attribute's name (`set-attr`, `remove-attr`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// CSS properties and values (`set-style`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<BTreeMap<String, String>>,
    /// Where `reveal-json` takes its text from: `json-ld`, or `state:<name>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// Storage names to delete before load, by pattern (`*` for any characters).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forget {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cookies: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session: Vec<String>,
}

impl Forget {
    fn is_empty(&self) -> bool {
        self.cookies.is_empty() && self.local.is_empty() && self.session.is_empty()
    }
}

/// Request headers for the site: only these two, only to values from a fixed list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Headers {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referer: Option<String>,
    #[serde(
        default,
        rename = "user-agent",
        skip_serializing_if = "Option::is_none"
    )]
    pub user_agent: Option<String>,
}

impl Headers {
    fn is_empty(&self) -> bool {
        self.referer.is_none() && self.user_agent.is_none()
    }
}

/// A health check for the verifier: `min-text` (`chars` at least), `absent` or `present`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub expect: String,
    pub sel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<u32>,
}

/// How to tell that the site changed and the recipe is stale: what it acted on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fingerprint {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selectors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
}

impl Fingerprint {
    fn is_empty(&self) -> bool {
        self.selectors.is_empty() && self.hosts.is_empty()
    }
}

impl Recipe {
    /// The id a recipe of this origin, site and version has.
    pub fn id_for(origin: Origin, site: &str, version: u32) -> String {
        format!("{}:{site}:{version}", origin.name())
    }
}
