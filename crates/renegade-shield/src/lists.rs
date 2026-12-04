//! Filter lists: which there are (the `lists` pack), the copies on disk (`<profile>/lists/`),
//! and the engine compiled from them, cached so that a start loads it instead of compiling.

use crate::Shield;
use crate::scriptlets::{self, Rules};
use adblock::lists::{ExpiresInterval, FilterFormat, FilterSet, ParseOptions, read_list_metadata};
use log::{info, warn};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("lists pack: {0}")]
    Pack(&'static str),
    #[error("not a filter list: {0}")]
    NotAList(&'static str),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("content rules: {0}")]
    ContentRules(&'static str),
}

/// Layer 3's rules from the filter lists: scriptlets ([`crate::scriptlets`]) and HTML filtering
/// (`##^`, see [`crate::html_rules_in`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListRules {
    pub scriptlets: Rules,
    pub html: String,
}

/// A filter list of the `lists` pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListInfo {
    /// Also the name of its file on disk.
    pub id: String,
    pub name: String,
    /// Where it is downloaded from: its publisher's address, then mirrors, tried in order.
    /// Never empty.
    pub urls: Vec<String>,
    /// On until the user says otherwise.
    pub default: bool,
    /// A hosts file (`0.0.0.0 ads.example`, or one name per line), not the filter syntax:
    /// each name is blocked as `||name^` would be.
    pub hosts: bool,
    /// Its scriptlet rules may run the scriptlets uBlock Origin keeps for its own lists
    /// ([`crate::scriptlets::TRUSTED`]).
    pub trusted: bool,
}

/// The lists of a `lists` pack (`packs/lists/lists.json`). Pack data is checked like any
/// input: a list whose id could not be a plain file name, whose address is not HTTPS, or whose
/// format is unknown is left out, and so is a mirror that is not HTTPS.
pub fn index(json: &str) -> Result<Vec<ListInfo>, Error> {
    let pack: Value = serde_json::from_str(json).map_err(|_| Error::Pack("not JSON"))?;
    let lists = pack["lists"].as_array().ok_or(Error::Pack("no lists"))?;
    let https = |url: &&str| url.starts_with("https://");
    Ok(lists
        .iter()
        .filter_map(|list| {
            let id = list["id"].as_str()?;
            let url = list["url"].as_str()?;
            let id_ok = !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            let hosts = match list["format"].as_str() {
                None => Some(false),
                Some("hosts") => Some(true),
                Some(_) => None,
            };
            let (true, true, Some(hosts)) = (id_ok, https(&url), hosts) else {
                warn!("lists pack: list {id:?} left out (bad id, not https, or unknown format)");
                return None;
            };
            let mirrors = list["mirrors"].as_array().into_iter().flatten();
            let mirrors = mirrors.filter_map(Value::as_str).filter(|mirror| {
                https(mirror) || {
                    warn!("lists pack: a mirror of {id} left out (not https)");
                    false
                }
            });
            Some(ListInfo {
                id: id.to_owned(),
                name: list["name"].as_str().unwrap_or(id).to_owned(),
                urls: std::iter::once(url)
                    .chain(mirrors)
                    .map(str::to_owned)
                    .collect(),
                default: list["default"].as_bool().unwrap_or(false),
                hosts,
                trusted: list["trusted"].as_bool().unwrap_or(false),
            })
        })
        .collect())
}

/// Whether a download is a filter list that may replace a working one: not a captive portal's
/// page, not an empty answer, not too big.
pub fn check_list(body: &[u8]) -> Result<(), Error> {
    if body.len() > MAX_LIST_BYTES {
        return Err(Error::NotAList("too big"));
    }
    let text = std::str::from_utf8(body).map_err(|_| Error::NotAList("not UTF-8"))?;
    let start = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if start.is_empty() {
        return Err(Error::NotAList("empty"));
    }
    if start.starts_with('<') {
        return Err(Error::NotAList("a web page"));
    }
    Ok(())
}

/// How long a list without an `! Expires:` line stays fresh.
const DEFAULT_EXPIRY: Duration = Duration::from_secs(4 * 24 * 3600);
/// The shortest a list stays fresh, whatever its `! Expires:` line says (one host list asks
/// for every hour, 5 MB each time).
const MIN_EXPIRY: Duration = Duration::from_secs(12 * 3600);
/// The biggest download kept. The largest list in the pack is about 15 MB.
const MAX_LIST_BYTES: usize = 32 << 20;
/// The first line of `engine.lists`. Change it when compiling changes, so that caches made by
/// an older Renegade are rebuilt.
const CACHE_FORMAT: &str = "renegade-shield cache 2";

/// The lists' folder: `<id>.txt` per list as downloaded, `engine.dat` the compiled engine,
/// `engine.lists` which lists it holds.
#[derive(Clone, Debug)]
pub struct Lists {
    dir: PathBuf,
    /// The hosts anti-adblock walls load from: a line that blocks one of them on every site
    /// is left out when the lists compile (see [`Lists::with_wall_loaders`]).
    wall_loaders: Arc<BTreeSet<String>>,
}

impl Lists {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            wall_loaders: Arc::default(),
        }
    }

    /// The `shield-core` pack's `wall-loaders.txt`: one host name per line, `!` comments.
    /// Blocked on every site, which host lists do, these hosts make a site's anti-adblock
    /// script raise its wall; the filter lists block them only on the sites they name, with
    /// the fixes that go with it, and those rules stay.
    pub fn with_wall_loaders(mut self, text: &str) -> Self {
        let names = text.lines().map(str::trim);
        let names = names.filter(|line| !line.is_empty() && !line.starts_with('!'));
        self.wall_loaders = Arc::new(names.map(str::to_ascii_lowercase).collect());
        self
    }

    /// Whether `line` blocks a wall loader on every site: `||name^`, or a hosts file's
    /// `0.0.0.0 name` or bare `name`. A rule with options (`$domain=`, `$popup`) is not one.
    fn blocks_a_loader_everywhere(&self, line: &str) -> bool {
        let line = line.split(" #").next().unwrap_or_default().trim();
        let name = match line
            .strip_prefix("||")
            .and_then(|rest| rest.strip_suffix('^'))
        {
            Some(name) => name,
            None => {
                let mut words = line.split_whitespace();
                match (words.next(), words.next(), words.next()) {
                    (Some(address), Some(name), None)
                        if address.parse::<std::net::IpAddr>().is_ok() =>
                    {
                        name
                    }
                    (Some(name), None, None) => name,
                    _ => return false,
                }
            }
        };
        self.wall_loaders.contains(name)
    }

    /// The second line of `engine.lists`: the wall loaders the engine was compiled without.
    fn loaders_line(&self) -> String {
        let names: Vec<&str> = self.wall_loaders.iter().map(String::as_str).collect();
        format!("wall loaders: {}", names.join(" "))
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.txt"))
    }

    /// Whether list `id` needs downloading: there is no copy, or the copy is older than its
    /// `! Expires:` line says it may be (four days without one, twelve hours at least), or the
    /// clock went back past it.
    pub fn due(&self, id: &str, now: SystemTime) -> bool {
        let path = self.file(id);
        let Ok(saved) = fs::metadata(&path).and_then(|m| m.modified()) else {
            return true;
        };
        let expires = head(&path)
            .and_then(|head| read_list_metadata(&head).expires)
            .map_or(DEFAULT_EXPIRY, |expires| match expires {
                ExpiresInterval::Days(days) => Duration::from_secs(u64::from(days) * 24 * 3600),
                ExpiresInterval::Hours(hours) => Duration::from_secs(u64::from(hours) * 3600),
            })
            .max(MIN_EXPIRY);
        now.duration_since(saved).map_or(true, |age| age >= expires)
    }

    /// Keeps a downloaded list, replacing the old copy whole. A download is checked first: a
    /// captive portal's page or an empty answer must not replace a working list.
    pub fn save(&self, id: &str, body: &[u8]) -> Result<(), Error> {
        check_list(body)?;
        write_whole(&self.dir, &self.file(id), body)
    }

    /// When list `id` was last downloaded, if it is on disk.
    pub fn updated(&self, id: &str) -> Option<SystemTime> {
        fs::metadata(self.file(id)).and_then(|m| m.modified()).ok()
    }

    /// The engine compiled last time, if there is one, and whether it is fresh: compiled from
    /// exactly `ids`, all of them on disk, none changed since.
    pub fn cached(&self, ids: &[String]) -> (Option<adblock::Engine>, bool) {
        let engine = fs::read(self.dir.join("engine.dat")).ok().and_then(|data| {
            let mut engine = adblock::Engine::default();
            engine.deserialize(&data).ok().map(|()| engine)
        });
        let fresh = engine.is_some() && self.cache_holds(ids);
        (engine, fresh)
    }

    /// `engine.lists` holds a line per compiled list: its id and the modification time its file
    /// had then. Times are compared for equality only, never ordered against another file's: a
    /// file's time comes from the file system's clock, which on Linux lags the system clock by
    /// up to a tick, so "older than `engine.dat`" is not reliable.
    fn cache_holds(&self, ids: &[String]) -> bool {
        let Ok(listed) = fs::read_to_string(self.dir.join("engine.lists")) else {
            return false;
        };
        let mut lines = listed.lines();
        if lines.next() != Some(CACHE_FORMAT) || lines.next() != Some(&self.loaders_line()) {
            return false;
        }
        let compiled: HashMap<&str, &str> = lines.filter_map(|line| line.split_once(' ')).collect();
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        compiled.len() == wanted.len()
            && wanted.iter().all(|id| {
                let now = fs::metadata(self.file(id)).ok().and_then(|m| stamp(&m));
                compiled
                    .get(id)
                    .is_some_and(|then| now.is_some_and(|now| now.to_string() == *then))
            })
    }

    /// Layer 3's rules in those of `lists` that are on disk, which the compiled engine does
    /// not keep apart: read again from their files, a few MB, some ten milliseconds.
    pub fn layer3_rules(&self, lists: &[ListInfo]) -> ListRules {
        let mut rules = ListRules::default();
        for list in lists.iter().filter(|list| !list.hosts) {
            let Ok(text) = fs::read_to_string(self.file(&list.id)) else {
                continue;
            };
            let into = match list.trusted {
                true => &mut rules.scriptlets.trusted,
                false => &mut rules.scriptlets.other,
            };
            for line in scriptlets::rules_in(&text) {
                into.push_str(line);
                into.push('\n');
            }
            for line in crate::html_rules_in(&text) {
                rules.html.push_str(line);
                rules.html.push('\n');
            }
        }
        rules
    }

    /// Those of `lists` that are on disk as one filter set, the wall loaders left out, with an
    /// `<id> <stamp>` line per list read. `debug` keeps each rule's text (content rules need it).
    fn filter_set(&self, lists: &[ListInfo], debug: bool) -> (FilterSet, Vec<String>) {
        let mut set = FilterSet::new(debug);
        let mut compiled = Vec::new();
        for list in lists {
            let id = &list.id;
            // The time and the text from one open file, so they belong to the same copy.
            let read = fs::File::open(self.file(id)).and_then(|mut file| {
                let mut text = String::new();
                file.read_to_string(&mut text)?;
                Ok((file.metadata()?, text))
            });
            match read {
                Ok((meta, mut text)) => {
                    if !self.wall_loaders.is_empty() {
                        let lines = text.lines().filter(|l| !self.blocks_a_loader_everywhere(l));
                        text = lines.collect::<Vec<_>>().join("\n");
                    }
                    let format = match list.hosts {
                        true => FilterFormat::Hosts,
                        false => FilterFormat::Standard,
                    };
                    let options = ParseOptions {
                        format,
                        ..Default::default()
                    };
                    set.add_filter_list(text, options);
                    // A file without a time is compiled but never makes the cache fresh.
                    compiled.push(format!("{id} {}", stamp(&meta).unwrap_or(0)));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => warn!("filter list {id} not read: {e}"),
            }
        }
        (set, compiled)
    }

    /// Compiles those of `lists` that are on disk into an engine, and caches it.
    pub fn compile(&self, lists: &[ListInfo]) -> adblock::Engine {
        let (set, compiled) = self.filter_set(lists, false);
        let engine = adblock::Engine::new_with_filter_set(set);
        // engine.lists goes first and comes back last: in between, the cache does not claim to
        // be fresh.
        let listed = self.dir.join("engine.lists");
        let cached = match fs::remove_file(&listed) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(Error::Io {
                path: listed.clone(),
                source,
            }),
        }
        .and_then(|()| write_whole(&self.dir, &self.dir.join("engine.dat"), &engine.serialize()))
        .and_then(|()| {
            let text = format!(
                "{CACHE_FORMAT}\n{}\n{}\n",
                self.loaders_line(),
                compiled.join("\n")
            );
            write_whole(&self.dir, &listed, text.as_bytes())
        });
        if let Err(e) = cached {
            warn!("the compiled filter lists are not cached: {e}");
        }
        engine
    }
    /// Those of `lists` that are on disk as WebKit content rule lists (iOS, D153): JSON arrays
    /// for `WKContentRuleListStore.compileContentRuleList`, each at most `limit` rules long.
    /// What a content rule can say is converted by `adblock`'s own converter (Brave's, for its
    /// iOS app): blocking rules, `$third-party`, `$domain`, resource types, exceptions, and
    /// plain cosmetic selectors. Stand-ins, `$removeparam`, `$csp`, procedural cosmetics and
    /// scriptlets cannot be said, and are left out. A list's exceptions only reach its own
    /// rules, so every list carries all the exceptions, after its share of the other rules.
    pub fn content_rules(&self, lists: &[ListInfo], limit: usize) -> Result<Vec<String>, Error> {
        use adblock::content_blocking::CbType;
        let (set, _) = self.filter_set(lists, true);
        let (rules, _) = set
            .into_content_blocking()
            .map_err(|()| Error::ContentRules("the filter set keeps no rule text"))?;
        // `adblock` 0.13.6 drops a trailing `^` but escapes one inside a pattern
        // (`||host^*/events`) into a literal `\^`, which no address has: a separator is any
        // character but a letter, a digit or `_-.%` (WebKit matches without case by default).
        let rules = rules.into_iter().map(|mut rule| {
            rule.trigger.url_filter = rule.trigger.url_filter.replace(r"\^", "[^a-z0-9_.%-]");
            rule
        });
        let (exceptions, others): (Vec<_>, Vec<_>) =
            rules.partition(|rule| rule.action.typ == CbType::IgnorePreviousRules);
        let room = limit.saturating_sub(exceptions.len());
        if room == 0 {
            return Err(Error::ContentRules("more exceptions than one list holds"));
        }
        let chunks: Vec<_> = match others.is_empty() {
            true => vec![&[][..]],
            false => others.chunks(room).collect(),
        };
        Ok(chunks
            .into_iter()
            .map(|chunk| {
                let list: Vec<_> = chunk.iter().chain(&exceptions).collect();
                // ponytail: `CbRule` is plain data; serializing it cannot fail.
                serde_json::to_string(&list).unwrap_or_default()
            })
            .collect())
    }
}

/// A file's modification time in nanoseconds since 1970, as recorded in `engine.lists`.
fn stamp(meta: &fs::Metadata) -> Option<u128> {
    let since = meta.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH);
    since.ok().map(|since| since.as_nanos())
}

/// The start of a file, where a list's header is (`adblock` reads its first 1024 characters).
fn head(path: &Path) -> Option<String> {
    let mut head = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(4096).read_to_end(&mut head))
        .ok()?;
    Some(String::from_utf8_lossy(&head).into_owned())
}

/// Writes `path` whole or not at all: a crash leaves the old file or the new one.
fn write_whole(dir: &Path, path: &Path, data: &[u8]) -> Result<(), Error> {
    let io = |source| Error::Io {
        path: path.to_owned(),
        source,
    };
    fs::create_dir_all(dir).map_err(io)?;
    let part = path.with_extension("part");
    fs::write(&part, data).map_err(io)?;
    fs::rename(&part, path).map_err(io)
}

/// Saves downloaded lists and compiles the chosen ones into the shield on a thread of its own,
/// so that neither the UI thread nor the IO thread waits for the disk or for a compile (a
/// second or two for the default lists). Jobs that pile up while it works are done as one.
pub struct Compiler {
    jobs: mpsc::Sender<Job>,
}

struct Job {
    save: Vec<(String, Vec<u8>)>,
    lists: Vec<ListInfo>,
}

impl Compiler {
    pub fn start(shield: Arc<Shield>, lists: Lists) -> Self {
        let (jobs, waiting) = mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("renegade-lists".into())
            .spawn(move || {
                while let Ok(mut job) = waiting.recv() {
                    // The newest choice of lists wins; every download is still kept.
                    while let Ok(next) = waiting.try_recv() {
                        job.save.extend(next.save);
                        job.lists = next.lists;
                    }
                    for (id, body) in job.save {
                        match lists.save(&id, &body) {
                            Ok(()) => info!("filter list {id} updated ({} KB)", body.len() / 1024),
                            Err(e) => warn!("filter list {id} not kept: {e}"),
                        }
                    }
                    let started = Instant::now();
                    let engine = lists.compile(&job.lists);
                    info!(
                        "{} filter lists compiled in {} ms",
                        job.lists.len(),
                        started.elapsed().as_millis()
                    );
                    shield.set_engine(engine);
                    shield.set_layer3_rules(lists.layer3_rules(&job.lists));
                }
            });
        if let Err(e) = thread {
            log::error!("could not start the filter list thread; lists stay as they are: {e}");
        }
        Self { jobs }
    }

    /// Keeps the downloads in `save` (list id, body), then compiles `lists` into the shield.
    pub fn compile(&self, lists: Vec<ListInfo>, save: Vec<(String, Vec<u8>)>) {
        let _ = self.jobs.send(Job { save, lists });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use renegade_engine::{Request, ResourceKind, Verdict};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("renegade-shield-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn lists(&self) -> Lists {
            Lists::new(self.0.clone())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Filter lists by these ids.
    fn infos(list: &[&str]) -> Vec<ListInfo> {
        list.iter()
            .map(|id| ListInfo {
                id: id.to_string(),
                name: id.to_string(),
                urls: vec![format!("https://lists.example/{id}.txt")],
                default: true,
                hosts: false,
                trusted: false,
            })
            .collect()
    }

    fn ad(url: &str) -> Request {
        Request {
            url: url.into(),
            method: "GET".into(),
            source: "https://news.example/".into(),
            page: "https://news.example/".into(),
            kind: ResourceKind::Script,
            ..Default::default()
        }
    }

    fn set_age(lists: &Lists, id: &str, age: Duration) {
        let file = fs::File::options()
            .write(true)
            .open(lists.file(id))
            .unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }

    #[test]
    fn the_seed_pack_lists_https_lists_with_safe_ids() {
        let seed = index(include_str!("../../../packs/lists/lists.json")).unwrap();
        assert!(seed.len() >= 8);
        assert!(
            seed.iter()
                .any(|l| l.id == "easylist" && l.default && !l.trusted)
        );
        // uBlock Origin's own lists may run its trusted scriptlets, as in uBlock Origin.
        assert!(
            seed.iter()
                .filter(|l| l.trusted)
                .all(|l| l.id.starts_with("ublock-"))
        );
        assert!(seed.iter().any(|l| l.id == "ublock-filters" && l.trusted));
        assert!(
            seed.iter().any(|l| !l.default),
            "big lists are off until chosen"
        );
        let bad = index(
            r#"{"lists": [
                {"id": "../escape", "url": "https://a.example/l.txt"},
                {"id": "Upper", "url": "https://a.example/l.txt"},
                {"id": "plain", "url": "http://a.example/l.txt"},
                {"id": "odd", "url": "https://a.example/l.txt", "format": "dnsmasq"},
                {"id": "good", "url": "https://a.example/l.txt", "default": true,
                 "mirrors": ["https://b.example/l.txt", "http://c.example/l.txt"]},
                {"id": "names", "url": "https://a.example/h.txt", "format": "hosts"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            bad,
            [
                ListInfo {
                    id: "good".into(),
                    name: "good".into(),
                    urls: vec![
                        "https://a.example/l.txt".into(),
                        "https://b.example/l.txt".into()
                    ],
                    default: true,
                    hosts: false,
                    trusted: false,
                },
                ListInfo {
                    id: "names".into(),
                    name: "names".into(),
                    urls: vec!["https://a.example/h.txt".into()],
                    default: false,
                    hosts: true,
                    trusted: false,
                }
            ]
        );
        assert!(
            seed.iter()
                .all(|l| l.urls.iter().all(|u| u.starts_with("https://")))
        );
        assert!(seed.iter().any(|l| l.hosts), "host lists are in the pack");
        assert!(
            seed.iter()
                .any(|l| l.id == "stevenblack" && l.hosts && l.default),
            "StevenBlack's hosts are on by default"
        );
        assert!(index("[]").is_err() && index("no").is_err());
    }

    #[test]
    fn only_filter_lists_are_kept() {
        let dir = TempDir::new("save");
        let lists = dir.lists();
        let refused = |body: &[u8]| matches!(lists.save("x", body), Err(Error::NotAList(_)));
        assert!(refused(b""));
        assert!(refused(b" \r\n"));
        assert!(refused(
            b"\n<!DOCTYPE html><title>Sign in to the Wi-Fi</title>"
        ));
        assert!(refused(b"\xef\xbb\xbf<html>"));
        assert!(refused(&[0xff, 0xfe, 0x00]));
        assert!(refused(&vec![b'!'; MAX_LIST_BYTES + 1]));
        assert!(!lists.file("x").exists());
        lists
            .save("x", b"[Adblock Plus 2.0]\n||ads.example^\n")
            .unwrap();
        assert!(lists.file("x").exists());
    }

    #[test]
    fn a_list_is_due_when_missing_or_expired() {
        let dir = TempDir::new("due");
        let lists = dir.lists();
        assert!(lists.due("hourly", SystemTime::now()));
        lists
            .save("hourly", b"! Title: H\n! Expires: 8 hours\n||a.example^\n")
            .unwrap();
        lists.save("plain", b"||b.example^\n").unwrap();
        let now = SystemTime::now();
        assert!(!lists.due("hourly", now) && !lists.due("plain", now));
        // Eight hours asked, twelve at least.
        set_age(&lists, "hourly", Duration::from_secs(9 * 3600));
        assert!(!lists.due("hourly", SystemTime::now()));
        set_age(&lists, "hourly", Duration::from_secs(13 * 3600));
        set_age(&lists, "plain", Duration::from_secs(13 * 3600));
        assert!(lists.due("hourly", SystemTime::now()));
        // Without an `! Expires:` line, four days.
        assert!(!lists.due("plain", SystemTime::now()));
        set_age(&lists, "plain", Duration::from_secs(5 * 24 * 3600));
        assert!(lists.due("plain", SystemTime::now()));
        // A clock that went back.
        assert!(lists.due("plain", SystemTime::UNIX_EPOCH));
    }

    #[test]
    fn the_cache_is_fresh_only_for_the_same_unchanged_lists() {
        let dir = TempDir::new("cache");
        let lists = dir.lists();
        assert!(matches!(lists.cached(&ids(&["a"])), (None, false)));
        lists.save("a", b"||a.example^\n").unwrap();
        lists.save("b", b"||b.example^\n").unwrap();
        set_age(&lists, "a", Duration::from_secs(60));
        set_age(&lists, "b", Duration::from_secs(60));
        lists.compile(&infos(&["a", "b"]));

        let (engine, fresh) = lists.cached(&ids(&["b", "a"]));
        assert!(fresh);
        let shield = Shield::new(engine.unwrap(), []);
        assert_eq!(shield.check(&ad("https://a.example/x.js")), Verdict::Block);
        assert_eq!(shield.check(&ad("https://b.example/x.js")), Verdict::Block);

        // Another choice of lists, or a list newer than the cache: still loaded, not fresh.
        assert!(matches!(lists.cached(&ids(&["a"])), (Some(_), false)));
        lists.save("b", b"||c.example^\n").unwrap();
        set_age(&lists, "b", Duration::ZERO);
        assert!(matches!(lists.cached(&ids(&["a", "b"])), (Some(_), false)));
        // A list chosen but never downloaded is not in the engine: not fresh until it is.
        lists.compile(&infos(&["a", "b", "never"]));
        assert!(matches!(
            lists.cached(&ids(&["a", "b", "never"])),
            (Some(_), false)
        ));
        assert!(matches!(lists.cached(&ids(&["a", "b"])), (Some(_), true)));
        // A damaged cache is no cache.
        fs::write(dir.0.join("engine.dat"), b"damaged").unwrap();
        assert!(matches!(lists.cached(&ids(&["a", "b"])), (None, false)));
    }

    #[test]
    fn the_compiler_keeps_downloads_and_swaps_the_engine_in() {
        let dir = TempDir::new("compiler");
        let shield = Arc::new(Shield::new(adblock::Engine::default(), []));
        let compiler = Compiler::start(shield.clone(), dir.lists());
        compiler.compile(
            infos(&["a", "b"]),
            vec![
                ("a".into(), b"||a.example^\n".to_vec()),
                ("b".into(), b"<html>portal</html>".to_vec()),
            ],
        );
        // The compiler's thread swaps the engine in: wait for it, within a bound.
        let deadline = Instant::now() + Duration::from_secs(10);
        while shield.check(&ad("https://a.example/x.js")) != Verdict::Block {
            assert!(Instant::now() < deadline, "the new engine never came");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(dir.lists().file("a").exists() && !dir.lists().file("b").exists());
        assert!(matches!(dir.lists().cached(&ids(&["a"])), (Some(_), true)));
    }

    #[test]
    fn wall_loaders_are_not_blocked_everywhere_but_where_a_list_names_the_site() {
        let dir = TempDir::new("loaders");
        let plain = Lists::new(dir.0.clone());
        let lists = plain
            .clone()
            .with_wall_loaders("! the walls' hosts\nhtml-load.example\n");
        lists
            .save("h", b"0.0.0.0 html-load.example\n0.0.0.0 ads.example\n")
            .unwrap();
        lists
            .save(
                "f",
                b"||html-load.example^\n||html-load.example^$domain=walled.example\n",
            )
            .unwrap();
        let mut chosen = infos(&["h", "f"]);
        chosen[0].hosts = true;
        let shield = Shield::new(lists.compile(&chosen), []);
        let from = |page: &str, url: &str| {
            shield.check(&Request {
                page: page.into(),
                source: page.into(),
                ..ad(url)
            })
        };
        assert_eq!(
            from("https://news.example/", "https://html-load.example/l.js"),
            Verdict::Allow
        );
        assert_eq!(
            from("https://walled.example/", "https://html-load.example/l.js"),
            Verdict::Block
        );
        assert_eq!(
            from("https://news.example/", "https://ads.example/a.js"),
            Verdict::Block
        );
        // A cache made without the same wall loaders is not fresh.
        assert!(matches!(lists.cached(&ids(&["h", "f"])), (Some(_), true)));
        assert!(matches!(plain.cached(&ids(&["h", "f"])), (Some(_), false)));
        // The shipped list parses.
        let shipped =
            plain.with_wall_loaders(include_str!("../../../packs/shield-core/wall-loaders.txt"));
        assert!(shipped.blocks_a_loader_everywhere("0.0.0.0 html-load.com # anti-adblock"));
        assert!(shipped.blocks_a_loader_everywhere("||html-load.com^"));
        assert!(!shipped.blocks_a_loader_everywhere("||html-load.com^$popup"));
    }

    #[test]
    fn a_hosts_file_blocks_its_names() {
        let dir = TempDir::new("hosts");
        let lists = dir.lists();
        let hosts =
            "# Title: some hosts\n127.0.0.1 localhost\n0.0.0.0 ads.example\ntracker.example\n";
        lists.save("h", hosts.as_bytes()).unwrap();
        let mut list = infos(&["h"]);
        list[0].hosts = true;
        let shield = Shield::new(lists.compile(&list), []);
        assert_eq!(
            shield.check(&ad("https://ads.example/a.js")),
            Verdict::Block
        );
        assert_eq!(
            shield.check(&ad("https://cdn.tracker.example/t.js")),
            Verdict::Block
        );
        assert_eq!(
            shield.check(&ad("https://news.example/app.js")),
            Verdict::Allow
        );
    }

    /// The content rules for `rules` as one list, parsed back.
    fn content_rules_of(rules: &str, limit: usize) -> Result<Vec<Vec<Value>>, Error> {
        let dir = TempDir::new(&format!("content-{}", rules.len()));
        let lists = dir.lists();
        lists.save("l", rules.as_bytes())?;
        let json = lists.content_rules(&infos(&["l"]), limit)?;
        Ok(json
            .iter()
            .map(|list| serde_json::from_str(list).unwrap())
            .collect())
    }

    fn action(rule: &Value) -> &str {
        rule["action"]["type"].as_str().unwrap()
    }

    #[test]
    fn content_rules_say_what_webkit_can_and_leave_out_the_rest() {
        let rules = "[Adblock Plus 2.0]\n\
            ||ads.example^\n\
            ||cdn.example^$third-party,script\n\
            @@||ads.example/ok.js\n\
            news.example##.ad-box\n\
            ##.banner\n\
            ||stand.example/vast.xml$redirect=noopvast-2.0\n\
            *$removeparam=utm_source\n\
            news.example##+js(set-constant, adsAllowed, true)\n\
            news.example##.promo:has-text(Sponsored)\n";
        let lists = content_rules_of(rules, 150_000).unwrap();
        assert_eq!(lists.len(), 1);
        let list = &lists[0];
        let text = serde_json::to_string(list).unwrap();
        let block = list.iter().find(|r| action(r) == "block").unwrap();
        assert!(
            block["trigger"]["url-filter"]
                .as_str()
                .unwrap()
                .contains("ads")
        );
        let third = list
            .iter()
            .find(|r| r["trigger"]["url-filter"].as_str().unwrap().contains("cdn"))
            .unwrap();
        assert_eq!(
            third["trigger"]["load-type"],
            serde_json::json!(["third-party"])
        );
        assert_eq!(
            third["trigger"]["resource-type"],
            serde_json::json!(["script"])
        );
        let hide: Vec<_> = list
            .iter()
            .filter(|r| action(r) == "css-display-none")
            .collect();
        assert!(hide.iter().any(|r| r["action"]["selector"] == ".ad-box"
            && r["trigger"]["if-domain"] == serde_json::json!(["news.example"])));
        assert!(hide.iter().any(|r| r["action"]["selector"] == ".banner"));
        // A stand-in, a query parameter, a scriptlet and a procedural selector cannot be said.
        for gone in ["stand", "utm_source", "adsAllowed", "Sponsored"] {
            assert!(!text.contains(gone), "{gone} in {text}");
        }
        // The exceptions come last: `ignore-previous-rules` reaches only the rules before it.
        let first_exception = list
            .iter()
            .position(|r| action(r) == "ignore-previous-rules");
        let first_exception = first_exception.unwrap();
        assert!(
            list[first_exception..]
                .iter()
                .all(|r| action(r) == "ignore-previous-rules")
        );
    }

    #[test]
    fn content_rules_split_into_lists_that_each_carry_every_exception() {
        let rules: String = (0..10).map(|n| format!("||ads{n}.example^\n")).collect();
        let rules = format!("{rules}@@||ads0.example/ok.js\n");
        let whole = content_rules_of(&rules, 150_000).unwrap();
        let exceptions = whole[0]
            .iter()
            .filter(|r| action(r) == "ignore-previous-rules")
            .count();
        assert!(exceptions >= 1);
        let lists = content_rules_of(&rules, exceptions + 4).unwrap();
        assert_eq!(lists.len(), 3, "10 blocks, 4 to a list");
        let blocks: usize = lists
            .iter()
            .map(|list| {
                assert!(list.len() <= exceptions + 4);
                let tail = &list[list.len() - exceptions..];
                assert!(tail.iter().all(|r| action(r) == "ignore-previous-rules"));
                list.len() - exceptions
            })
            .sum();
        assert_eq!(blocks, 10);
        assert!(matches!(
            content_rules_of(&rules, exceptions),
            Err(Error::ContentRules(_))
        ));
        assert_eq!(
            content_rules_of("! nothing\n", 10).unwrap(),
            vec![Vec::<Value>::new()]
        );
    }

    /// Every layer 1 fixture's blocked requests but pings are matched by a blocking content
    /// rule's `url-filter` (WebKit matches it case-insensitively by default). The trigger's
    /// other conditions are WebKit's to check, on a device (S12).
    #[test]
    fn content_rules_block_what_the_fixtures_block() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/shield");
        let mut checked = 0;
        let mut missed = Vec::new();
        for entry in fs::read_dir(root).unwrap() {
            let dir = entry.unwrap().path();
            let (Ok(rules), Ok(log)) = (
                fs::read_to_string(dir.join("rules.txt")),
                fs::read_to_string(dir.join("requests.json")),
            ) else {
                continue;
            };
            let list = &content_rules_of(&rules, 150_000).unwrap()[0];
            let filters: Vec<regex::Regex> = list
                .iter()
                .filter(|r| action(r) == "block")
                .map(|r| {
                    let filter = r["trigger"]["url-filter"].as_str().unwrap();
                    regex::RegexBuilder::new(filter)
                        .case_insensitive(true)
                        .build()
                        .unwrap()
                })
                .collect();
            let log: Value = serde_json::from_str(&log).unwrap();
            for request in log["requests"].as_array().unwrap() {
                // A stand-in blocks on WebKit; a `todo` is a known gap of layer 1 itself.
                let expect = request["expect"].as_str().unwrap_or_default();
                if !matches!(expect, "block" | "redirect") || request.get("todo").is_some() {
                    continue;
                }
                let url = request["url"].as_str().unwrap();
                if expect == "redirect" {
                    continue; // ponytail: `$redirect` rules are left out; their plain twin blocks, if the list has one.
                }
                // ponytail: `adblock`'s converter knows fewer resource types than WebKit (no
                // `ping`, `websocket`, `fetch`, `other`) and drops a rule that names only those
                // (`*$ping,third-party`). Upstream, or our own trigger for them, when it matters.
                let ping = request["type"] == "ping";
                if !ping && !filters.iter().any(|f| f.is_match(url)) {
                    missed.push(url.to_owned());
                }
                checked += 1;
            }
        }
        assert!(checked > 100, "only {checked} blocked requests checked");
        assert!(
            missed.is_empty(),
            "{} of {checked}: {missed:#?}",
            missed.len()
        );
    }
}
