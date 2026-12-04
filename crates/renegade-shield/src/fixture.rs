//! Recorded pages for layer 1's tests (`tests/fixtures/shield/<page>/`, see the README there):
//! the requests a page made, the verdict each must get, and the filter rules that decide them.
//! The corpus test checks every fixture; the `fixture` tool writes one from a page report.

use crate::{Shield, kind_named, type_name, verdict_name};
use adblock::resources::Resource;
use renegade_engine::{Request, ResourceKind};
use serde_json::Value;
use std::{fs, io, path::Path};

pub struct Fixture {
    pub about: String,
    /// The page's address.
    pub page: String,
    pub requests: Vec<Entry>,
    /// `rules.txt`: the filter rules, in the lists' syntax.
    pub rules: String,
}

#[derive(Clone)]
pub struct Entry {
    pub url: String,
    /// Who asked, when it was not the page itself (a frame, a script's origin).
    pub source: Option<String>,
    pub kind: ResourceKind,
    /// `allow`, `block` or `redirect` ([`verdict_name`]).
    pub expect: &'static str,
    /// Why Shield does not give `expect` yet: a known gap. The test lists it instead of failing,
    /// and fails once the gap is closed, so that the note goes.
    pub todo: Option<String>,
}

/// What [`Fixture::check`] found.
#[derive(Debug, Default)]
pub struct Checked {
    /// Requests that do not get the verdict they expect, or `todo`s that are done.
    pub failures: Vec<String>,
    /// `todo` requests still open.
    pub open: Vec<String>,
}

impl Fixture {
    pub fn read(dir: &Path) -> Result<Self, String> {
        let text =
            |name: &str| fs::read_to_string(dir.join(name)).map_err(|e| format!("{name}: {e}"));
        let log: Value = serde_json::from_str(&text("requests.json")?)
            .map_err(|e| format!("requests.json: {e}"))?;
        let field = |entry: &Value, name: &str| entry[name].as_str().map(str::to_owned);
        let requests = log["requests"]
            .as_array()
            .ok_or("requests.json: no requests")?
            .iter()
            .map(|entry| {
                let url = field(entry, "url").ok_or("a request without a url")?;
                let bad = |what: &str| format!("{url}: {what}");
                let kind = entry["type"].as_str().and_then(kind_named);
                let expect = entry["expect"].as_str().and_then(|name| {
                    ["allow", "block", "redirect"]
                        .into_iter()
                        .find(|v| *v == name)
                });
                Ok(Entry {
                    source: field(entry, "source"),
                    kind: kind.ok_or_else(|| bad("unknown type"))?,
                    expect: expect.ok_or_else(|| bad("expect is not allow, block or redirect"))?,
                    todo: field(entry, "todo"),
                    url,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            about: field(&log, "about").unwrap_or_default(),
            page: field(&log, "page").ok_or("requests.json: no page")?,
            requests,
            rules: text("rules.txt")?,
        })
    }

    /// Writes `requests.json` and `rules.txt` into `dir`, one request per line so that a diff
    /// shows what changed.
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        let quote = |s: &str| Value::from(s).to_string();
        let lines: Vec<String> = self
            .requests
            .iter()
            .map(|entry| {
                let mut line = format!(
                    "    {{ \"url\": {}, \"type\": {}",
                    quote(&entry.url),
                    quote(type_name(entry.kind))
                );
                if let Some(source) = &entry.source {
                    line += &format!(", \"source\": {}", quote(source));
                }
                line += &format!(", \"expect\": {}", quote(entry.expect));
                if let Some(todo) = &entry.todo {
                    line += &format!(", \"todo\": {}", quote(todo));
                }
                line + " }"
            })
            .collect();
        let json = format!(
            "{{\n  \"about\": {},\n  \"page\": {},\n  \"requests\": [\n{}\n  ]\n}}\n",
            quote(&self.about),
            quote(&self.page),
            lines.join(",\n")
        );
        fs::create_dir_all(dir)?;
        fs::write(dir.join("requests.json"), json)?;
        fs::write(dir.join("rules.txt"), &self.rules)
    }

    /// Compiles the fixture's rules and asks layer 1 about each request, as a tab would, with
    /// `stand_ins` for the `$redirect` rules ([`crate::stand_ins`]).
    pub fn check(&self, stand_ins: &[Resource]) -> Checked {
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(self.rules.clone(), Default::default());
        let shield = Shield::new(adblock::Engine::default(), []);
        shield.set_stand_ins(stand_ins.to_vec());
        shield.set_engine(adblock::Engine::new_with_filter_set(set));
        let mut checked = Checked::default();
        for entry in &self.requests {
            let verdict = shield.check(&Request {
                view: None,
                url: entry.url.clone(),
                method: "GET".into(),
                source: entry.source.clone().unwrap_or_else(|| self.page.clone()),
                page: self.page.clone(),
                kind: entry.kind,
                identity: String::new(),
                referrer: String::new(),
            });
            let said = format!("{} ({})", entry.url, type_name(entry.kind));
            let verdict = verdict_name(&verdict);
            match (&entry.todo, verdict == entry.expect) {
                (None, true) => {}
                (None, false) => checked
                    .failures
                    .push(format!("{said}: {verdict} instead of {}", entry.expect)),
                (Some(todo), false) => checked.open.push(format!("{said}: {todo}")),
                (Some(_), true) => checked
                    .failures
                    .push(format!("{said}: works now, remove its todo")),
            }
        }
        checked
    }
}

impl Fixture {
    /// The fewest of `candidates` (the lists' lines with a `redirect` option) that, added to
    /// the fixture's rules, give `entry` its stand-in. `adblock` never names the `redirect-rule`
    /// line that chose a stand-in, so the candidates are halved for as long as one half alone
    /// still does it. Empty when the rules already do, or when not even all the candidates do.
    pub fn stand_in_lines(
        &self,
        entry: &Entry,
        stand_ins: &[Resource],
        candidates: &[String],
    ) -> Vec<String> {
        let gives = |lines: &[String]| {
            let alone = Fixture {
                about: String::new(),
                page: self.page.clone(),
                requests: vec![entry.clone()],
                rules: format!("{}\n{}\n", self.rules, lines.join("\n")),
            };
            alone.check(stand_ins).failures.is_empty()
        };
        if gives(&[]) || !gives(candidates) {
            return Vec::new();
        }
        let mut lines = candidates;
        while lines.len() > 1 {
            let (a, b) = lines.split_at(lines.len() / 2);
            lines = match (gives(a), gives(b)) {
                (true, _) => a,
                (_, true) => b,
                _ => break, // it takes lines from both halves
            };
        }
        lines.to_vec()
    }
}

/// `request`'s address and source without their queries and fragments, when Shield decides the
/// bare request the same way, by the same rules; as they were otherwise. A query can carry
/// identifiers, of the user among others (AGENTS.md rule 1), so it is kept only where a rule
/// needs it: an ad server's whole request is blocked by its host, and says nothing more.
pub fn without_needless_queries(shield: &Shield, request: &Request) -> (String, String) {
    let bare = Request {
        url: without_query(&request.url).to_owned(),
        source: without_query(&request.source).to_owned(),
        ..request.clone()
    };
    let same = verdict_name(&shield.check(&bare)) == verdict_name(&shield.check(request))
        && shield.rules_matched(&bare) == shield.rules_matched(request);
    match same {
        true => (bare.url, bare.source),
        false => (request.url.clone(), request.source.clone()),
    }
}

/// `url` without its query and fragment.
pub fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(url: &str, expect: &'static str, todo: Option<&str>) -> Entry {
        Entry {
            url: url.into(),
            source: None,
            kind: ResourceKind::Script,
            expect,
            todo: todo.map(Into::into),
        }
    }

    #[test]
    fn a_todo_is_listed_until_it_works_then_fails_until_it_goes() {
        let fixture = Fixture {
            about: String::new(),
            page: "https://news.example/".into(),
            requests: vec![
                entry("https://ads.example/a.js", "block", None),
                entry("https://news.example/app.js", "block", None),
                entry(
                    "https://ad.news.example/a.js",
                    "block",
                    Some("an ad got through"),
                ),
                entry("https://ads.example/b.js", "block", Some("fixed")),
            ],
            rules: "||ads.example^\n".into(),
        };
        let checked = fixture.check(&[]);
        assert_eq!(
            checked.failures,
            [
                "https://news.example/app.js (script): allow instead of block",
                "https://ads.example/b.js (script): works now, remove its todo",
            ]
        );
        assert_eq!(
            checked.open,
            ["https://ad.news.example/a.js (script): an ad got through"]
        );
    }

    #[test]
    fn a_query_is_kept_only_where_a_rule_needs_it() {
        let mut set = adblock::lists::FilterSet::new(false);
        let rules = "||ads.example^\n/pixel?track=$image\n";
        set.add_filter_list(rules.into(), Default::default());
        let shield = Shield::new(adblock::Engine::default(), []);
        shield.set_engine(adblock::Engine::new_with_filter_set(set));
        let request = |url: &str, kind| Request {
            url: url.into(),
            source: "https://news.example/story?session=7".into(),
            page: "https://news.example/story".into(),
            kind,
            ..Request::default()
        };
        let bare = |url, kind| without_needless_queries(&shield, &request(url, kind));
        // Blocked by its host: the query and the source's are dropped.
        assert_eq!(
            bare("https://ads.example/ad?uid=42#x", ResourceKind::Script),
            (
                "https://ads.example/ad".into(),
                "https://news.example/story".into()
            )
        );
        // A rule needs the query: both stay as they were.
        assert_eq!(
            bare("https://cdn.example/pixel?track=1", ResourceKind::Image).0,
            "https://cdn.example/pixel?track=1"
        );
        // No rule at all: dropped.
        assert_eq!(
            bare("https://news.example/app.js?v=3", ResourceKind::Script).0,
            "https://news.example/app.js"
        );
    }

    #[test]
    fn the_line_that_chose_a_stand_in_is_found() {
        let stand_ins = crate::stand_ins(
            &fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../packs/shield-core/stand-ins.json"
            ))
            .unwrap(),
        )
        .unwrap();
        let fixture = Fixture {
            about: String::new(),
            page: "https://news.example/".into(),
            requests: vec![entry("https://tags.example/gtm.js", "redirect", None)],
            rules: "||tags.example^\n".into(),
        };
        let candidates: Vec<String> = [
            "||cdn.example/a.js$script,redirect=noopjs",
            "||other.example^$redirect-rule=noopjs",
            "||tags.example/gtm.js$script,redirect-rule=googletagmanager_gtm.js",
            "||elsewhere.example^$xhr,redirect-rule=nooptext",
            "*$image,redirect-rule=1x1.gif,domain=photos.example",
        ]
        .map(Into::into)
        .into();
        let lines = fixture.stand_in_lines(&fixture.requests[0], &stand_ins, &candidates);
        assert_eq!(lines, [candidates[2].clone()]);
        // A rule that already gives the stand-in needs nothing more.
        let decided = Fixture {
            rules: format!("{}{}\n", fixture.rules, candidates[2]),
            ..fixture
        };
        assert!(
            decided
                .stand_in_lines(&decided.requests[0], &stand_ins, &candidates)
                .is_empty()
        );
    }

    #[test]
    fn what_is_written_reads_back() {
        let dir = std::env::temp_dir().join(format!("renegade-fixture-{}", std::process::id()));
        let fixture = Fixture {
            about: "a \"quoted\" note".into(),
            page: "https://news.example/".into(),
            requests: vec![Entry {
                source: Some("https://cdn.example".into()),
                ..entry("https://ads.example/a.js", "block", Some("why"))
            }],
            rules: "||ads.example^\n".into(),
        };
        fixture.write(&dir).unwrap();
        let read = Fixture::read(&dir).unwrap();
        assert_eq!((read.about, read.page), (fixture.about, fixture.page));
        assert_eq!(read.rules, fixture.rules);
        let (a, b) = (&read.requests[0], &fixture.requests[0]);
        assert_eq!((&a.url, &a.source, a.kind), (&b.url, &b.source, b.kind));
        assert_eq!((a.expect, &a.todo), (b.expect, &b.todo));
        // Not a verdict: refused.
        fs::write(
            dir.join("requests.json"),
            r#"{"page": "https://a.example/", "requests": [{"url": "https://a.example/x", "type": "script", "expect": "maybe"}]}"#,
        )
        .unwrap();
        assert!(Fixture::read(&dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
