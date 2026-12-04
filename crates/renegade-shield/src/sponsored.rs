//! Sponsored content and suggestions (docs/specs/shield.md): the cosmetic rules are the
//! `shield-core` pack's `sponsored.txt` ([`Shield::set_sponsored`](crate::Shield::set_sponsored));
//! this is the suggestion filter. Search suggestions a search engine answers are cut down to
//! plain query completions before the address bar shows them: never a sponsored, trending or
//! shopping entry, never an address. How each engine answers, and the words that mark what is
//! not a plain completion, are the search pack's (`packs/search/engines.json`).
//!
//! The address bar (`renegade-app`'s omnibox, off by default) puts every answer through it.

use serde_json::Value;

/// How an engine answers a suggestion request (its `suggest` entry in the search pack).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggest {
    pub format: Format,
    /// The key of the engine's own entry types in an OpenSearch answer's extras (Google's
    /// `google:suggesttype`), and the types that are plain completions.
    pub types: Option<(String, Vec<String>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `[typed, [completions], [descriptions], [addresses], {extras}]`.
    OpenSearch,
    /// `[{ "phrase": completion, … }]`.
    Phrases,
}

/// The longest completion kept, and how many.
const LENGTH_MAX: usize = 200;
const COUNT_MAX: usize = 10;

/// An engine's `suggest` entry, if it has one the filter knows.
pub fn suggest(engine: &Value) -> Option<Suggest> {
    let entry = &engine["suggest"];
    let format = match entry["format"].as_str()? {
        "opensearch" => Format::OpenSearch,
        "phrases" => Format::Phrases,
        _ => return None,
    };
    let types = entry["types"].as_str().map(|key| {
        let keep = entry["keep"].as_array().map_or(&[][..], Vec::as_slice);
        let keep = keep.iter().filter_map(Value::as_str).map(str::to_owned);
        (key.to_owned(), keep.collect())
    });
    Some(Suggest { format, types })
}

/// The search pack's `suggestionMarkers`: words that, in an entry's description or flags,
/// mark it as sponsored, trending or shopping. Lower case.
pub fn markers(pack: &Value) -> Vec<String> {
    let all = pack["suggestionMarkers"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let all = all.iter().filter_map(Value::as_str).map(str::to_lowercase);
    all.filter(|m| !m.is_empty() && m.chars().count() <= 40)
        .collect()
}

/// The plain query completions in an engine's answer `body`, at most ten, in its order.
pub fn plain_completions(suggest: &Suggest, markers: &[String], body: &[u8]) -> Vec<String> {
    let Ok(answer) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    let marked = |text: &str| {
        let text = text.to_lowercase();
        let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
        markers.iter().any(|m| match m.contains(' ') {
            true => text.contains(m.as_str()),
            false => words.contains(&m.as_str()),
        })
    };
    let mut kept: Vec<String> = Vec::new();
    let mut keep = |text: &str| {
        let text = text.trim();
        let plain = !text.is_empty()
            && text.chars().count() <= LENGTH_MAX
            && !text.chars().any(char::is_control)
            && !looks_like_address(text);
        if plain && !kept.iter().any(|k| k == text) && kept.len() < COUNT_MAX {
            kept.push(text.to_owned());
        }
    };
    match suggest.format {
        Format::OpenSearch => {
            let list = |i: usize| answer[i].as_array().map_or(&[][..], Vec::as_slice);
            let types = suggest.types.as_ref().map(|(key, keep)| {
                let types = answer[4][key.as_str()]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice);
                (types, keep)
            });
            for (i, completion) in list(1).iter().enumerate() {
                let Some(text) = completion.as_str() else {
                    continue;
                };
                let description = list(2).get(i).and_then(Value::as_str).unwrap_or_default();
                if marked(description)
                    || list(3)
                        .get(i)
                        .and_then(Value::as_str)
                        .is_some_and(|u| !u.is_empty())
                {
                    continue;
                }
                if let Some((types, keep)) = types
                    && let Some(kind) = types.get(i).and_then(Value::as_str)
                    && !keep.iter().any(|k| k == kind)
                {
                    continue;
                }
                keep(text);
            }
        }
        Format::Phrases => {
            for entry in answer.as_array().map_or(&[][..], Vec::as_slice) {
                let Some(text) = entry["phrase"].as_str() else {
                    continue;
                };
                // A flag the entry carries, true, or a kind other than a query, marks it.
                let flagged = entry.as_object().is_some_and(|fields| {
                    fields.iter().any(|(name, value)| {
                        (value.as_bool() == Some(true) && marked(name))
                            || (name == "type" && value.as_str().is_some_and(|t| t != "query"))
                    })
                });
                if !flagged {
                    keep(text);
                }
            }
        }
    }
    kept
}

/// An address rather than a query (`example.com`, `https://…`, `www.…`): the address bar finds
/// those itself, from history and bookmarks.
fn looks_like_address(text: &str) -> bool {
    if text.contains("://") || text.starts_with("www.") {
        return true;
    }
    let host = text.split('/').next().unwrap_or(text);
    !text.contains(' ')
        && host.contains('.')
        && host
            .rsplit('.')
            .next()
            .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack() -> Value {
        serde_json::from_str(include_str!("../../../packs/search/engines.json")).unwrap()
    }

    fn fixture(name: &str) -> Vec<u8> {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/suggest");
        std::fs::read(dir.join(name)).unwrap()
    }

    #[test]
    fn no_sponsored_or_trending_entry_survives_the_filter() {
        let markers = markers(&pack());
        assert!(
            markers.contains(&"sponsored".to_owned()) && markers.contains(&"trending".to_owned())
        );
        // An answer with entry types and descriptions: only the plain queries are left.
        let typed = Suggest {
            format: Format::OpenSearch,
            types: Some(("google:suggesttype".into(), vec!["QUERY".into()])),
        };
        assert_eq!(
            plain_completions(&typed, &markers, &fixture("opensearch-marked.json")),
            ["laptop deals", "laptop stand", "laptop for students"]
        );
        // Flags on entries.
        let phrases = Suggest {
            format: Format::Phrases,
            types: None,
        };
        assert_eq!(
            plain_completions(&phrases, &markers, &fixture("phrases-marked.json")),
            ["weather tomorrow", "weather radar"]
        );
        // A plain list stays as it is, less what is not a query.
        let plain = Suggest {
            format: Format::OpenSearch,
            types: None,
        };
        assert_eq!(
            plain_completions(&plain, &markers, &fixture("opensearch-plain.json")),
            ["rust book", "rust borrow checker", "rust by example"]
        );
        assert!(plain_completions(&plain, &markers, b"not json").is_empty());
    }

    #[test]
    fn the_search_packs_engines_say_how_they_answer() {
        let pack = pack();
        let engines = pack["engines"].as_array().unwrap();
        let ddg = engines.iter().find(|e| e["id"] == "duckduckgo").unwrap();
        assert_eq!(
            suggest(ddg),
            Some(Suggest {
                format: Format::OpenSearch,
                types: None
            })
        );
        // Every engine with suggestions has an address of its own for them, `https`.
        for engine in engines.iter().filter(|e| suggest(e).is_some()) {
            let url = engine["suggest"]["url"].as_str().unwrap();
            assert!(
                url.starts_with("https://") && url.contains("{query}"),
                "{url}"
            );
        }
        assert_eq!(
            suggest(&serde_json::json!({ "suggest": { "format": "xml" } })),
            None
        );
    }

    #[test]
    fn addresses_are_not_completions() {
        for text in [
            "example.com",
            "news.example.co.uk/page",
            "https://x.example",
            "www.example",
        ] {
            assert!(looks_like_address(text), "{text}");
        }
        for text in [
            "rust 1.80",
            "what is 3.5 percent",
            "node.js tutorial for beginners",
        ] {
            assert!(!looks_like_address(text), "{text}");
        }
    }

    #[test]
    fn the_sponsored_rules_apply_on_their_sites_with_a_way_back() {
        let shield = crate::Shield::new(adblock::Engine::default(), []);
        shield.set_sponsored(include_str!("../../../packs/shield-core/sponsored.txt"));
        let all = |url: &str| {
            let cosmetic = shield.cosmetic(url);
            let procedural = cosmetic.procedural.iter().map(|p| p.to_string());
            cosmetic
                .hide
                .into_iter()
                .chain(procedural)
                .collect::<Vec<_>>()
                .join("\n")
        };
        // Every country's shop, and the shopping blocks of search engines.
        for url in [
            "https://www.amazon.de/s?k=laptop",
            "https://www.amazon.co.uk/dp/B000000000",
        ] {
            let rules = all(url);
            assert!(
                rules.contains("sp_detail") && rules.contains("sp-sponsored-result"),
                "{url}"
            );
        }
        assert!(all("https://www.bing.com/search?q=laptop").contains("li.b_ad"));
        assert!(all("https://www.google.fr/search?q=laptop").contains(".cu-container"));
        assert!(!all("https://news.example/").contains("sp_detail"));
        // A recipe's exception (the verifier's, when a rule takes a page's content) takes one off.
        let limits = include_str!("../../../packs/shield-core/recipe-limits.json");
        let limits = renegade_recipes::Limits::from_json(limits).unwrap();
        let recipe = serde_json::json!({
            "id": "verifier:bing.com:1", "site": "bing.com", "origin": "verifier", "version": 1,
            "created": "2026-11-24", "filters": ["bing.com#@#li.b_ad"],
        });
        let recipe = renegade_recipes::validate(&recipe.to_string(), &limits).unwrap();
        shield.set_recipes(&renegade_recipes::compile(&[&recipe]));
        assert!(!all("https://www.bing.com/search?q=laptop").contains("li.b_ad"));
        // Paused: the agent's answer carries no rules at all (`agent::hear`).
        let start = r#"{"t":"start"}"#;
        shield.set_paused("amazon.de", true);
        let page = "https://www.amazon.de/s?k=laptop";
        match crate::agent::hear(&shield, page, page, start) {
            crate::agent::Heard::Answer(answer) => assert!(!answer.contains("sp_detail")),
            other => panic!("{other:?}"),
        }
    }
}
