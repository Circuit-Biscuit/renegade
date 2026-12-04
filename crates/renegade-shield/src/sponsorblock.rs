//! SponsorBlock (docs/specs/shield.md, YouTube): the sponsor reads and other segments of a video,
//! from SponsorBlock's crowdsourced database (CC BY-NC-SA 4.0, credited in the UI; D32), which
//! the page agent skips or marks on the progress bar.
//!
//! Only a hash prefix leaves the machine: the first [`PREFIX`] hex characters of the SHA-256 of
//! the video's id. SponsorBlock answers with every video it knows in that prefix (some hundred),
//! and the video's own segments are picked out of the answer here, so it never learns which
//! video plays. The lookup goes through the engine's network with no cookies (D22). Answers are
//! kept in memory for an hour, never on disk.
//!
//! The `shield-core` pack's `sponsorblock.json` says where: the endpoint, the sites, the player.

use crate::{Error, site};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Hex characters of the hash that are sent: 65,536 buckets, some hundred known videos in each.
/// A privacy guarantee, so not the pack's to say.
pub const PREFIX: usize = 4;
/// How long an answer is used before it is asked for again: segments come in as people watch.
const KEEP: Duration = Duration::from_secs(60 * 60);
/// How long a failed lookup is not tried again.
const KEEP_FAILED: Duration = Duration::from_secs(5 * 60);
/// Answers kept at most, and lookups at once: one video plays at a time.
const KEPT_MAX: usize = 64;
const FETCHING_MAX: usize = 2;

/// A segment category of the pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub label: String,
    /// Its colour on the progress bar, `#rrggbb`.
    color: String,
    /// Skipped as playback enters it; otherwise marked, with a button to skip it.
    skip: bool,
}

/// The `shield-core` pack's `sponsorblock.json`, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    /// The hash-prefix endpoint: the prefix goes right after it.
    api: String,
    /// The sites (registrable domains) whose videos SponsorBlock knows.
    sites: Vec<String>,
    /// Where a page's address carries the video's id: query parameters, and first path
    /// segments followed by the id.
    query: Vec<String>,
    paths: Vec<String>,
    /// CSS selectors: the player, its video, the player's state while it shows an ad, and its
    /// progress bar.
    player: String,
    video: String,
    ad: String,
    bar: String,
    pub categories: Vec<Category>,
}

/// What the user chose in Settings › Shield: the ladder (rule 7), from skipping segments to
/// marking them only (each with its button to skip) to not looking them up at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Skip,
    Mark,
    Off,
}

impl Mode {
    pub fn named(name: &str) -> Option<Mode> {
        [Mode::Skip, Mode::Mark, Mode::Off]
            .into_iter()
            .find(|mode| mode.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Skip => "skip",
            Mode::Mark => "mark",
            Mode::Off => "off",
        }
    }
}

/// A segment of a video: its category's id, and where it starts and ends, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub category: String,
    pub start: f64,
    pub end: f64,
}

/// Reads the pack. Pack data may come from the network one day (the packs channel): the
/// selectors reach the page's `querySelector` only, the colours its style, the labels its text.
pub fn pack(text: &str) -> Result<Pack, Error> {
    let pack: Value =
        serde_json::from_str(text).map_err(|_| Error::Pack("sponsorblock.json is not JSON"))?;
    let text = |key: &str| {
        pack[key]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 300 && !s.chars().any(char::is_control))
            .map(str::to_owned)
    };
    let names = |key: &str, ok: fn(char) -> bool| -> Option<Vec<String>> {
        let list = pack[key].as_array().filter(|l| l.len() <= 10)?;
        let name = |n: &Value| {
            n.as_str()
                .filter(|n| (1..=63).contains(&n.len()) && n.chars().all(ok))
                .map(str::to_owned)
        };
        list.iter().map(name).collect()
    };
    // Only over TLS, to a named host, as written: the prefix goes right after it. A URL that
    // parses into something else than its text (spaces, backslashes, a user name) is refused.
    let api = text("api").filter(|a| {
        url::Url::parse(a).is_ok_and(|url| {
            url.scheme() == "https"
                && url.host_str().is_some_and(|host| !host.is_empty())
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path().ends_with('/')
                && url.as_str() == a
        })
    });
    let host = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || ".-".contains(c);
    let word = |c: char| c.is_ascii_alphanumeric() || "_-".contains(c);
    let lower = |c: char| c.is_ascii_lowercase() || c == '_';
    let categories = pack["categories"].as_array().map(|all| {
        all.iter()
            .map(|c| {
                let id = c["id"]
                    .as_str()
                    .filter(|id| (1..=30).contains(&id.len()) && id.chars().all(lower))?;
                let label = c["label"].as_str().filter(|l| {
                    (1..=40).contains(&l.chars().count()) && !l.chars().any(char::is_control)
                })?;
                let color = c["color"].as_str().filter(|c| {
                    c.len() == 7
                        && c.starts_with('#')
                        && c[1..].chars().all(|h| h.is_ascii_hexdigit())
                })?;
                Some(Category {
                    id: id.to_owned(),
                    label: label.to_owned(),
                    color: color.to_owned(),
                    skip: c["skip"].as_bool()?,
                })
            })
            .collect::<Option<Vec<_>>>()
    });
    let categories = categories
        .flatten()
        .filter(|all| (1..=20).contains(&all.len()))
        .ok_or(Error::Pack(
            "sponsorblock.json: a category is not id, label, colour and skip",
        ))?;
    let sites = names("sites", host).filter(|s| !s.is_empty());
    match (api, sites, names("query", word), names("paths", word)) {
        (Some(api), Some(sites), Some(query), Some(paths)) => Ok(Pack {
            api,
            sites,
            query,
            paths,
            player: text("player").ok_or(Error::Pack("sponsorblock.json: no player"))?,
            video: text("video").ok_or(Error::Pack("sponsorblock.json: no video"))?,
            ad: text("ad").ok_or(Error::Pack("sponsorblock.json: no ad state"))?,
            bar: text("bar").ok_or(Error::Pack("sponsorblock.json: no progress bar"))?,
            categories,
        }),
        _ => Err(Error::Pack(
            "sponsorblock.json: the endpoint, sites, query or paths do not read",
        )),
    }
}

impl Pack {
    /// The pack as `mode` leaves it: every category marked only, or nothing at all.
    pub fn with_mode(&self, mode: Mode) -> Option<Pack> {
        let mut pack = self.clone();
        match mode {
            Mode::Skip => {}
            Mode::Mark => pack.categories.iter_mut().for_each(|c| c.skip = false),
            Mode::Off => return None,
        }
        Some(pack)
    }

    /// SponsorBlock knows the videos of the page or frame at `url`.
    pub fn covers(&self, url: &str) -> bool {
        site(url).is_some_and(|site| self.sites.contains(&site))
    }

    /// The label of category `id`, if the pack has it.
    pub fn label(&self, id: &str) -> Option<&str> {
        let category = self.categories.iter().find(|c| c.id == id)?;
        Some(&category.label)
    }

    /// What the page agent gets: where the video's id is, the player's parts, the categories.
    pub fn agent(&self) -> Value {
        let categories: Vec<Value> = self
            .categories
            .iter()
            .map(|c| json!({ "id": c.id, "label": c.label, "color": c.color, "skip": c.skip }))
            .collect();
        json!({
            "query": self.query,
            "paths": self.paths,
            "player": self.player,
            "video": self.video,
            "ad": self.ad,
            "bar": self.bar,
            "categories": categories,
        })
    }

    /// The lookup's address for a hash prefix: the endpoint, the prefix, the categories asked
    /// for (the same for everyone who keeps the pack's).
    pub fn url(&self, prefix: &str) -> String {
        let ids: Vec<&str> = self.categories.iter().map(|c| c.id.as_str()).collect();
        let list = Value::from(ids).to_string();
        let list: String = url::form_urlencoded::byte_serialize(list.as_bytes()).collect();
        format!("{}{prefix}?categories={list}", self.api)
    }
}

/// An id as YouTube's are: 11 characters of `A-Z a-z 0-9 - _`. What a page names is page
/// content: nothing else is looked up.
pub fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The first [`PREFIX`] hex characters of the SHA-256 of `id`: all that is sent.
pub fn prefix(id: &str) -> String {
    let hash = ring::digest::digest(&ring::digest::SHA256, id.as_bytes());
    let hex: String = hash.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    hex[..PREFIX].to_owned()
}

/// SponsorBlock's answer for a prefix: each video it names, with its segments to skip. What does
/// not read as one is left out: the answer comes from the network.
fn answer(body: &[u8]) -> HashMap<String, Vec<Segment>> {
    let Ok(Value::Array(videos)) = serde_json::from_slice::<Value>(body) else {
        return HashMap::new();
    };
    let video = |video: &Value| {
        let id = video["videoID"].as_str().filter(|id| is_video_id(id))?;
        let segments = video["segments"].as_array()?.iter().take(100);
        Some((id.to_owned(), segments.filter_map(segment).collect()))
    };
    videos.iter().take(10_000).filter_map(video).collect()
}

fn segment(segment: &Value) -> Option<Segment> {
    // `mute`, `full` and the rest are not segments to skip.
    if segment.get("actionType").is_some_and(|a| a != "skip") {
        return None;
    }
    let category = segment["category"].as_str()?;
    let start = segment["segment"][0].as_f64()?;
    let end = segment["segment"][1].as_f64()?;
    // A day at most: no video is longer.
    (category.len() <= 30 && 0.0 <= start && start < end && end <= 86_400.0).then(|| Segment {
        category: category.to_owned(),
        start,
        end,
    })
}

/// SponsorBlock's answers, by prefix, and the lookups under way: in memory only.
#[derive(Default)]
pub struct Lookups {
    /// Prefix → until when it is used, and the videos it names.
    kept: HashMap<String, (Instant, HashMap<String, Vec<Segment>>)>,
    /// The engine's fetch id → its prefix.
    fetching: HashMap<u64, String>,
}

impl Lookups {
    /// The segments of video `id` in the pack's categories, or `None` while its answer is not
    /// in. Then `fetch`, given the lookup's address, starts it and returns the fetch's id.
    pub fn segments(
        &mut self,
        pack: &Pack,
        id: &str,
        now: Instant,
        fetch: impl FnOnce(&str) -> u64,
    ) -> Option<Vec<Segment>> {
        let prefix = prefix(id);
        if let Some((until, videos)) = self.kept.get(&prefix)
            && *until > now
        {
            let all = videos.get(id).map_or(&[][..], Vec::as_slice);
            let known = all.iter().filter(|s| pack.label(&s.category).is_some());
            return Some(known.cloned().collect());
        }
        let asked = self.fetching.values().any(|p| *p == prefix);
        if !asked && self.fetching.len() < FETCHING_MAX {
            self.fetching.insert(fetch(&pack.url(&prefix)), prefix);
        }
        None
    }

    /// A fetch ended. If it was a lookup, its answer is kept (a failure as no segments, for a
    /// few minutes); returns whether it was.
    pub fn fetched(&mut self, id: u64, result: &Result<Vec<u8>, String>, now: Instant) -> bool {
        let Some(prefix) = self.fetching.remove(&id) else {
            return false;
        };
        let (keep, videos) = match result {
            Ok(body) => (KEEP, answer(body)),
            // SponsorBlock's answer when it knows no video in the prefix. ponytail: the
            // engine's wording of a status (`Engine::fetch`); a status of its own if another
            // caller needs one.
            Err(why) if why == "HTTP status 404" => (KEEP, HashMap::new()),
            Err(why) => {
                log::warn!("SponsorBlock: the lookup failed ({why})");
                (KEEP_FAILED, HashMap::new())
            }
        };
        self.kept.retain(|_, (until, _)| *until > now);
        if self.kept.len() >= KEPT_MAX {
            let oldest = self.kept.iter().min_by_key(|(_, (until, _))| *until);
            if let Some(oldest) = oldest.map(|(prefix, _)| prefix.clone()) {
                self.kept.remove(&oldest);
            }
        }
        self.kept.insert(prefix, (now + keep, videos));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACK: &str = include_str!("../../../packs/shield-core/sponsorblock.json");
    /// A hand-made answer for the prefix of `rnGdTest001`, as SponsorBlock gives one: the video
    /// among others that share its prefix, and entries that must be left out
    /// (tests/fixtures/README.md).
    const ANSWER: &[u8] = include_bytes!("../../../tests/fixtures/sponsorblock/answer.json");
    const VIDEO: &str = "rnGdTest001";

    #[test]
    fn the_shipped_pack_reads() {
        let pack = pack(PACK).unwrap();
        assert_eq!(pack.label("sponsor"), Some("Sponsor"));
        assert!(pack.covers("https://www.youtube.com/watch?v=rnGdTest001"));
        assert!(pack.covers("https://www.youtube-nocookie.com/embed/rnGdTest001"));
        assert!(!pack.covers("https://youtube.example/watch?v=rnGdTest001"));
        let agent = pack.agent();
        assert_eq!(agent["query"], json!(["v"]));
        assert_eq!(
            agent["categories"][0],
            json!({ "id": "sponsor", "label": "Sponsor", "color": "#00d400", "skip": true })
        );
        // The ladder: marked only, then nothing.
        let marked = pack.with_mode(Mode::Mark).unwrap();
        assert!(marked.categories.iter().all(|c| !c.skip));
        assert_eq!(pack.with_mode(Mode::Off), None);
        assert_eq!(Mode::named("mark"), Some(Mode::Mark));
        assert_eq!(Mode::named("sometimes"), None);
    }

    #[test]
    fn a_pack_that_does_not_read_is_refused() {
        // The prefix only ever goes over TLS, to a named host.
        for api in [
            "http://sponsor.example/api/",
            "ws://sponsor.example/api/",
            "sponsor.example/api/",
            "https:///api/",
            "https://",
            "https://user:pass@sponsor.example/api/",
            "https://sponsor.example/api/?x=1/",
            "https://sponsor.example/api/#/",
            "https://sponsor.example/api",
            "https://sponsor.example\\api/",
            " https://sponsor.example/api/",
        ] {
            let mut bad: Value = serde_json::from_str(PACK).unwrap();
            bad["api"] = json!(api);
            assert!(pack(&bad.to_string()).is_err(), "{api}");
        }
        let mut good: Value = serde_json::from_str(PACK).unwrap();
        good["api"] = json!("https://sponsor.example:8443/api/skipSegments/");
        let good = pack(&good.to_string()).unwrap();
        assert!(
            good.url("5aae")
                .starts_with("https://sponsor.example:8443/api/skipSegments/5aae?")
        );
        let mut bad: Value = serde_json::from_str(PACK).unwrap();
        bad["categories"][0]["color"] = json!("red;background:url(x)");
        assert!(pack(&bad.to_string()).is_err());
        let mut bad: Value = serde_json::from_str(PACK).unwrap();
        bad["query"] = json!(["v\" onload"]);
        assert!(pack(&bad.to_string()).is_err());
    }

    #[test]
    fn only_a_hash_prefix_leaves_the_machine() {
        let pack = pack(PACK).unwrap();
        // SHA-256 as everyone computes it (the empty string's is e3b0c442…).
        assert_eq!(prefix(""), "e3b0");
        let prefix = prefix(VIDEO);
        assert_eq!(prefix.len(), PREFIX);
        let mut asked = Vec::new();
        let mut lookups = Lookups::default();
        let now = Instant::now();
        let found = lookups.segments(&pack, VIDEO, now, |url| {
            asked.push(url.to_owned());
            7
        });
        assert_eq!(found, None);
        assert_eq!(asked.len(), 1);
        let url = &asked[0];
        assert!(url.starts_with(&format!(
            "https://sponsor.ajay.app/api/skipSegments/{prefix}?categories=%5B%22sponsor%22"
        )));
        assert!(!url.contains(VIDEO));
        // Asked again while it runs: no second lookup.
        assert_eq!(
            lookups.segments(&pack, VIDEO, now, |_| unreachable!()),
            None
        );
    }

    #[test]
    fn the_videos_segments_are_picked_out_of_the_answer() {
        let pack = pack(PACK).unwrap();
        let mut lookups = Lookups::default();
        let now = Instant::now();
        lookups.segments(&pack, VIDEO, now, |_| 7);
        assert!(!lookups.fetched(8, &Ok(ANSWER.to_vec()), now)); // not a lookup
        assert!(lookups.fetched(7, &Ok(ANSWER.to_vec()), now));
        let found = lookups
            .segments(&pack, VIDEO, now, |_| unreachable!())
            .unwrap();
        // Its own skip segments in the pack's categories; not the `mute` one, not a category
        // the pack does not have, not the other videos'.
        let found: Vec<(&str, f64, f64)> = found
            .iter()
            .map(|s| (s.category.as_str(), s.start, s.end))
            .collect();
        assert_eq!(
            found,
            [
                ("intro", 0.0, 4.5),
                ("sponsor", 62.25, 105.0),
                ("selfpromo", 300.0, 312.5)
            ]
        );
        // Another video of the same prefix comes from the same answer; one SponsorBlock does not
        // know has none.
        let other = lookups.segments(&pack, "zzOtheraefm", now, |_| unreachable!());
        assert_eq!(other.map(|s| s.len()), Some(1));
        let unknown = lookups.segments(&pack, "kkUnknoaf5r", now, |_| unreachable!());
        assert_eq!(unknown, Some(vec![]));
        // An hour later it is asked for again.
        let later = now + KEEP + Duration::from_secs(1);
        assert_eq!(lookups.segments(&pack, VIDEO, later, |_| 9), None);
    }

    #[test]
    fn no_known_video_and_failures_are_kept_as_none() {
        let pack = pack(PACK).unwrap();
        let mut lookups = Lookups::default();
        let now = Instant::now();
        lookups.segments(&pack, VIDEO, now, |_| 1);
        lookups.fetched(1, &Err("HTTP status 404".to_owned()), now);
        assert_eq!(
            lookups.segments(&pack, VIDEO, now, |_| unreachable!()),
            Some(vec![])
        );
        let other = "abcdefghijk";
        lookups.segments(&pack, other, now, |_| 2);
        lookups.fetched(2, &Err("ERR_INTERNET_DISCONNECTED".to_owned()), now);
        assert_eq!(
            lookups.segments(&pack, other, now, |_| unreachable!()),
            Some(vec![])
        );
        // Tried again a few minutes later.
        let later = now + KEEP_FAILED + Duration::from_secs(1);
        assert_eq!(lookups.segments(&pack, other, later, |_| 3), None);
        // An answer that is not SponsorBlock's has no segments.
        lookups.fetched(3, &Ok(b"<html>".to_vec()), later);
        assert_eq!(
            lookups.segments(&pack, other, later, |_| unreachable!()),
            Some(vec![])
        );
    }

    #[test]
    fn lookups_are_few_and_answers_kept_bounded() {
        let pack = pack(PACK).unwrap();
        let mut lookups = Lookups::default();
        let now = Instant::now();
        // Two at once; a third waits for one of them.
        let ids = ["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc"];
        let mut started = 0;
        for id in ids {
            lookups.segments(&pack, id, now, |_| {
                started += 1;
                started
            });
        }
        assert_eq!(started, 2);
        assert!(lookups.fetched(1, &Ok(b"[]".to_vec()), now));
        assert!(lookups.fetched(2, &Ok(b"[]".to_vec()), now));
        for n in 1..=200 {
            let id = format!("{n:0>11}");
            lookups.segments(&pack, &id, now, |_| 1000 + n);
            lookups.fetched(1000 + n, &Ok(b"[]".to_vec()), now);
        }
        assert!(lookups.kept.len() <= KEPT_MAX);
        assert!(
            is_video_id("rnGdTest001") && !is_video_id("rnGdTest00") && !is_video_id("rnGd/est001")
        );
    }
}
