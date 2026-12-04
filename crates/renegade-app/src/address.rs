//! What the address bar does with typed text: go to it if it is an address, search for it
//! otherwise; where the chosen engine answers search suggestions (fetched only when they are on).

use anyhow::{Context, Result, bail};
use renegade_shield::sponsored::{self, Suggest};
use serde_json::Value;

/// A search engine's URL with `{query}` where the typed text goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchTemplate(String);

impl SearchTemplate {
    /// Pack data is checked like any input: the template must be HTTPS and contain `{query}`.
    fn new(template: &str) -> Option<Self> {
        (template.starts_with("https://") && template.contains("{query}"))
            .then(|| Self(template.to_owned()))
    }

    pub fn url(&self, query: &str) -> String {
        self.0.replace("{query}", &percent_encode(query))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEngine {
    pub id: String,
    pub name: String,
    pub template: SearchTemplate,
    /// Where it answers search suggestions, and in what form (the pack's `suggest`).
    pub suggest: Option<(SearchTemplate, Suggest)>,
}

/// The engines of a `search` pack (`packs/search/engines.json`) and its default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEngines {
    pub engines: Vec<SearchEngine>,
    pub default: String,
    /// Words that mark a suggestion as sponsored, trending or shopping (`suggestionMarkers`).
    pub markers: Vec<String>,
}

impl SearchEngines {
    /// An engine whose entry is not valid is left out; the default must be there.
    pub fn from_pack(json: &str) -> Result<Self> {
        let pack: Value = serde_json::from_str(json).context("search pack is not JSON")?;
        let default = pack["default"]
            .as_str()
            .context("search pack has no default")?;
        let engines: Vec<SearchEngine> = pack["engines"]
            .as_array()
            .context("search pack has no engines")?
            .iter()
            .filter_map(|engine| {
                let id = engine["id"].as_str()?;
                let Some(template) = engine["search"].as_str().and_then(SearchTemplate::new) else {
                    log::warn!("search pack: engine {id:?} left out (not https with {{query}})");
                    return None;
                };
                let suggest = engine["suggest"]["url"]
                    .as_str()
                    .and_then(SearchTemplate::new)
                    .zip(sponsored::suggest(engine));
                Some(SearchEngine {
                    id: id.to_owned(),
                    name: engine["name"].as_str().unwrap_or(id).to_owned(),
                    template,
                    suggest,
                })
            })
            .collect();
        if !engines.iter().any(|engine| engine.id == default) {
            bail!("search pack has no usable engine {default:?}");
        }
        Ok(Self {
            engines,
            default: default.to_owned(),
            markers: sponsored::markers(&pack),
        })
    }

    pub fn contains(&self, id: &str) -> bool {
        self.engines.iter().any(|engine| engine.id == id)
    }

    /// Engine `id`, or the default if there is no such engine.
    pub fn engine(&self, id: &str) -> &SearchEngine {
        let find = |id: &str| self.engines.iter().find(|engine| engine.id == id);
        find(id)
            .or_else(|| find(&self.default))
            .unwrap_or(&self.engines[0])
    }

    /// The search `url` is a results page of, by any engine of the pack: what was searched for.
    pub fn query_of(&self, url: &str) -> Option<String> {
        self.engines.iter().find_map(|engine| {
            let (head, tail) = engine.template.0.split_once("{query}")?;
            let rest = url.strip_prefix(head)?;
            let end = match tail.chars().next() {
                Some(next) => rest.find(next),
                None => rest.find(['&', '#']),
            };
            let query = percent_decode(&rest[..end.unwrap_or(rest.len())]);
            (!query.trim().is_empty()).then(|| query.trim().to_owned())
        })
    }

    /// The template of engine `id`, or of the default if there is no such engine.
    pub fn template(&self, id: &str) -> &SearchTemplate {
        &self.engine(id).template
    }
}

/// The URL to load for `text`, or `None` for nothing typed.
pub fn resolve(text: &str, search: &SearchTemplate) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if has_scheme(text) {
        return Some(text.to_owned());
    }
    if text.contains(char::is_whitespace) {
        return Some(search.url(text));
    }
    let authority = text.split(['/', '?', '#']).next().unwrap_or(text);
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    };
    let local = host == "localhost" || host.ends_with(".localhost") || is_ipv4(host);
    if local {
        // Plain HTTP for your own machine and the local network, where HTTPS rarely exists.
        return Some(format!("http://{text}"));
    }
    let labels: Vec<&str> = host.split('.').collect();
    let looks_like_domain = labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty())
        && labels
            .last()
            .is_some_and(|tld| tld.chars().all(char::is_alphabetic));
    if looks_like_domain {
        return Some(format!("https://{text}"));
    }
    Some(search.url(text))
}

/// `http://…`, `renegade://…`, `about:blank`, `data:…`; not `localhost:3000`.
fn has_scheme(text: &str) -> bool {
    if text.contains("://") {
        return true;
    }
    let scheme = text.split(':').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        scheme.as_str(),
        "about" | "data" | "file" | "view-source" | "chrome" | "mailto"
    ) && text.len() > scheme.len() + 1
}

fn is_ipv4(host: &str) -> bool {
    host.parse::<std::net::Ipv4Addr>().is_ok()
}

/// Everything but unreserved characters, as UTF-8 `%XX`.
/// `+` and `%XX` back to what was typed; anything malformed stays as it is.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[at], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                at += 1;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed() -> SearchEngines {
        SearchEngines::from_pack(include_str!("../../../packs/search/engines.json")).unwrap()
    }

    #[test]
    fn the_seed_pack_has_a_usable_default() {
        let engines = seed();
        assert_eq!(engines.default, "duckduckgo");
        assert!(engines.engines.len() > 1);
        assert!(
            engines
                .template("duckduckgo")
                .url("x")
                .starts_with("https://")
        );
        // An unknown choice falls back to the default.
        assert_eq!(engines.template("gone"), engines.template("duckduckgo"));
    }

    #[test]
    fn a_pack_template_must_be_https_with_a_query() {
        let pack = |default: &str, url: &str| {
            format!(
                r#"{{"default":"{default}","engines":[{{"id":"a","search":"https://a.test/?q={{query}}"}},{{"id":"b","search":"{url}"}}]}}"#
            )
        };
        assert_eq!(
            SearchEngines::from_pack(&pack("b", "https://b.test/?q={query}"))
                .unwrap()
                .engines
                .len(),
            2
        );
        // A bad entry is left out; a bad default is refused.
        let engines = SearchEngines::from_pack(&pack("a", "http://b.test/?q={query}")).unwrap();
        assert!(!engines.contains("b"));
        assert!(SearchEngines::from_pack(&pack("b", "https://b.test/")).is_err());
        assert!(SearchEngines::from_pack(r#"{"default":"x","engines":[]}"#).is_err());
    }

    #[test]
    fn a_results_page_says_what_was_searched_for() {
        let engines = seed();
        let url = resolve("rust lifetimes & you", engines.template("duckduckgo")).unwrap();
        assert_eq!(
            engines.query_of(&url).as_deref(),
            Some("rust lifetimes & you")
        );
        let brave = "https://search.brave.com/search?q=caf%C3%A9+cr%C3%A8me&source=web";
        assert_eq!(engines.query_of(brave).as_deref(), Some("café crème"));
        assert_eq!(engines.query_of("https://example.org/?q=x"), None);
        assert_eq!(engines.query_of("https://duckduckgo.com/?q="), None);
    }

    #[test]
    fn addresses_are_opened_and_everything_else_is_searched() {
        let search = SearchTemplate::new("https://s.test/?q={query}").unwrap();
        let go = |text: &str| resolve(text, &search);
        assert_eq!(go("  "), None);
        assert_eq!(go("example.org").as_deref(), Some("https://example.org"));
        assert_eq!(
            go("sub.example.org/a?b=c#d").as_deref(),
            Some("https://sub.example.org/a?b=c#d")
        );
        assert_eq!(
            go("http://example.org").as_deref(),
            Some("http://example.org")
        );
        assert_eq!(go("renegade://test/").as_deref(), Some("renegade://test/"));
        assert_eq!(go("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(
            go("localhost:3000/x").as_deref(),
            Some("http://localhost:3000/x")
        );
        assert_eq!(go("192.168.1.1").as_deref(), Some("http://192.168.1.1"));
        assert_eq!(
            go("rust borrow checker").as_deref(),
            Some("https://s.test/?q=rust%20borrow%20checker")
        );
        assert_eq!(
            go("what is 2+2?").as_deref(),
            Some("https://s.test/?q=what%20is%202%2B2%3F")
        );
        assert_eq!(
            go("renegade").as_deref(),
            Some("https://s.test/?q=renegade")
        );
        assert_eq!(go("v1.2").as_deref(), Some("https://s.test/?q=v1.2"));
        assert_eq!(go("about:").as_deref(), Some("https://s.test/?q=about%3A"));
        assert_eq!(go("café").as_deref(), Some("https://s.test/?q=caf%C3%A9"));
    }
}
