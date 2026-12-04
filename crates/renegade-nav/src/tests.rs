use super::*;
use renegade_store::Store;

const T0: i64 = 1_800_000_000_000;
const SECOND: i64 = 1_000;
const DAY: i64 = 86_400_000;

fn patterns() -> Patterns {
    Patterns::from_pack(
        r#"{ "about": "test", "sites": [ { "hosts": ["git.example"], "segments": 2 } ] }"#,
    )
    .unwrap()
}

fn history() -> History {
    History::open(StoredHistory::default(), patterns())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4 * a.abs().max(1.0)
}

fn destination<'h>(history: &'h History, prefix: &str) -> &'h Destination {
    let found = history.destinations().iter().find(|d| d.prefix == prefix);
    found.unwrap_or_else(|| panic!("no destination {prefix}"))
}

/// The visits written so far, as (url, kind, dwell).
fn visits(writes: &[HistoryWrite]) -> Vec<(String, String, i64)> {
    let mut urls = HashMap::new();
    let mut visits = Vec::new();
    for write in writes {
        match write {
            HistoryWrite::Url(u) => {
                urls.insert(u.id, u.url.clone());
            }
            HistoryWrite::Visit(v) => {
                visits.push((urls[&v.url].clone(), v.kind.clone(), v.dwell_ms))
            }
            _ => {}
        }
    }
    visits
}

/// A visit to `url` in tab 1, showing for `seconds`, then the tab moves on to a page of no
/// destination.
fn visit(history: &mut History, url: &str, kind: Kind, at: i64, seconds: i64) {
    history.navigated(1, url, "tabs", None, kind, true, at);
    history.navigated(
        1,
        "renegade://newtab/",
        "tabs",
        None,
        Kind::Link,
        true,
        at + seconds * SECOND,
    );
}

#[test]
fn dwell_weight_and_decay() {
    assert_eq!(dwell(0), 0.2);
    assert_eq!(dwell(4_999), 0.2);
    assert!(close(dwell(17_500), 0.6));
    assert_eq!(dwell(30_000), 1.0);
    assert_eq!(dwell(3_600_000), 1.0);
    let weights: Vec<f64> = KINDS.iter().map(|k| k.weight()).collect();
    assert_eq!(weights, [2.0, 1.0, 0.3, 0.3, 0.0, 0.0]);
    for kind in KINDS {
        assert_eq!(Kind::from_name(kind.name()), Some(kind));
    }
    assert!(close(
        contribution(Kind::Link, 30_000, T0, T0 + 30 * DAY),
        0.5
    ));
    assert!(close(
        contribution(Kind::Chosen, 30_000, T0, T0 + 60 * DAY),
        0.5
    ));
    // A clock that went back takes nothing away.
    assert_eq!(contribution(Kind::Link, 30_000, T0, T0 - DAY), 1.0);
}

#[test]
fn pages_group_into_destinations() {
    let patterns = patterns();
    let of = |url: &str| patterns.destination(&Url::parse(url).unwrap());
    let pair = |prefix: &str, name: &str| Some((prefix.to_owned(), name.to_owned()));
    assert_eq!(
        of("https://git.example/someone/diskvibe/issues/12?x=1#top"),
        pair("git.example/someone/diskvibe", "diskvibe")
    );
    assert_eq!(
        of("https://www.git.example/someone"),
        pair("git.example/someone", "someone")
    );
    assert_eq!(
        of("https://git.example/"),
        pair("git.example", "git.example")
    );
    assert_eq!(
        of("https://www.news.example/a/b"),
        pair("news.example", "news.example")
    );
    assert_eq!(
        of("http://localhost:8000/x"),
        pair("localhost:8000", "localhost")
    );
    assert_eq!(of("renegade://newtab/"), None);
    assert_eq!(of("file:///C:/x.html"), None);
    // Forty pages of one repository are one destination.
    let mut history = history();
    for n in 0..40 {
        let url = format!("https://git.example/someone/diskvibe/blob/main/f{n}.rs");
        visit(&mut history, &url, Kind::Link, T0 + n * DAY / 10, 40);
    }
    assert_eq!(history.destinations().len(), 1);
    assert_eq!(history.pages().len(), 40);
    assert_eq!(history.destinations()[0].visits(), 40);
    // A typo in the pack is refused, not ignored.
    let typo = r#"{ "sites": [ { "hosts": ["a.example"], "segment": 2 } ] }"#;
    assert!(Patterns::from_pack(typo).is_err());
}

#[test]
fn a_visit_counts_by_how_it_began_and_how_long_it_showed() {
    let mut h = history();
    // Typed, on screen for 40 s: weight 2, dwell 1. One visit is not a habit: a quarter of it.
    visit(&mut h, "https://a.example/", Kind::Chosen, T0, 40);
    let a = |h: &History| destination(h, "a.example").clone();
    assert_eq!(a(&h).visits(), 1);
    assert!(close(a(&h).habit(T0 + 40 * SECOND), 0.5), "{:?}", a(&h));
    // A link, a second visit: now it is a habit, 2 + 1.
    visit(
        &mut h,
        "https://a.example/b",
        Kind::Link,
        T0 + 60 * SECOND,
        40,
    );
    assert!(close(a(&h).habit(T0 + 100 * SECOND), 3.0));
    // A month later half of it is left.
    assert!(close(a(&h).habit(T0 + 100 * SECOND + 30 * DAY), 1.5));
    // Three seconds on screen: dwell 0.2.
    visit(&mut h, "https://b.example/", Kind::Link, T0, 3);
    visit(
        &mut h,
        "https://b.example/2",
        Kind::Link,
        T0 + 10 * SECOND,
        3,
    );
    assert!(close(
        destination(&h, "b.example").habit(T0 + 20 * SECOND),
        0.4
    ));
    // A tab opened in the background and never looked at counts for nothing; one looked at
    // later counts, for the time it showed.
    h.navigated(2, "https://c.example/", "tabs", None, Kind::Link, false, T0);
    h.closed(2, T0 + 60 * SECOND);
    assert_eq!(destination(&h, "c.example").visits(), 0);
    h.navigated(3, "https://d.example/", "tabs", None, Kind::Link, false, T0);
    h.shown(3, true, T0 + 100 * SECOND);
    h.shown(3, false, T0 + 110 * SECOND);
    h.shown(3, true, T0 + 200 * SECOND);
    h.shown(3, true, T0 + 205 * SECOND);
    h.closed(3, T0 + 210 * SECOND);
    let written = visits(&h.take_writes());
    let last = |url: &str| written.iter().rfind(|v| v.0 == url).cloned().unwrap();
    assert_eq!(
        last("https://c.example/"),
        ("https://c.example/".into(), "background".into(), 0)
    );
    assert_eq!(
        last("https://d.example/"),
        ("https://d.example/".into(), "link".into(), 20_000)
    );
    // A reload the app asked for is a visit of its own; the same address again, or another
    // fragment of it, is not.
    h.navigated(
        1,
        "https://e.example/#one",
        "tabs",
        None,
        Kind::Link,
        true,
        T0,
    );
    h.navigated(
        1,
        "https://e.example/#two",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + 10 * SECOND,
    );
    h.navigated(
        1,
        "https://e.example/",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + 20 * SECOND,
    );
    h.navigated(
        1,
        "https://e.example/",
        "tabs",
        None,
        Kind::Reload,
        true,
        T0 + 40 * SECOND,
    );
    h.closed(1, T0 + 80 * SECOND);
    let written = visits(&h.take_writes());
    assert_eq!(
        written,
        [
            ("https://e.example/".into(), "link".into(), 40_000),
            ("https://e.example/".into(), "reload".into(), 40_000)
        ]
    );
    let e = destination(&h, "e.example");
    assert!(close(e.habit(T0 + 80 * SECOND), 1.3));
}

#[test]
fn a_redirect_hop_counts_for_nothing_and_passes_on_how_it_began() {
    let mut h = history();
    h.navigated(
        1,
        "https://short.example/x",
        "tabs",
        None,
        Kind::Chosen,
        true,
        T0,
    );
    h.navigated(
        1,
        "https://a.example/long",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + 300,
    );
    h.navigated(
        1,
        "https://a.example/next",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + 60 * SECOND,
    );
    // The page the user chose to leave quickly was no hop: they asked for the next one.
    h.navigated(
        1,
        "https://b.example/",
        "tabs",
        None,
        Kind::Chosen,
        true,
        T0 + 60 * SECOND + 500,
    );
    h.closed(1, T0 + 120 * SECOND);
    let written = visits(&h.take_writes());
    let kinds: Vec<(&str, &str)> = written
        .iter()
        .map(|v| (v.0.as_str(), v.1.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("https://short.example/x", "hop"),
            ("https://a.example/long", "chosen"),
            ("https://a.example/next", "link"),
            ("https://b.example/", "chosen"),
        ]
    );
    assert_eq!(destination(&h, "short.example").visits(), 0);
}

#[test]
fn the_cached_habit_is_the_visits_added_up() {
    let mut h = history();
    let kinds = [
        Kind::Chosen,
        Kind::Link,
        Kind::Restored,
        Kind::Reload,
        Kind::Link,
    ];
    let urls = [
        "https://git.example/a/b/x",
        "https://git.example/a/b",
        "https://news.example/",
    ];
    for n in 0..60 {
        let n64 = n as i64;
        let tab = 1 + (n % 3) as u64;
        h.navigated(
            tab,
            urls[n % 3],
            "tabs",
            None,
            kinds[n % 5],
            n % 4 != 0,
            T0 + n64 * DAY,
        );
        h.shown(tab, true, T0 + n64 * DAY + 2 * SECOND);
        h.closed(tab, T0 + n64 * DAY + (n64 % 7) * 9 * SECOND);
    }
    let writes = h.take_writes();
    let now = T0 + 70 * DAY;
    assert_kept(&h, &writes, now, i64::MIN);
    // Thirty days of it expire: what is kept is still the remaining visits added up.
    let cutoff = T0 + 30 * DAY;
    h.expire(cutoff, now);
    assert_eq!(h.take_writes().last(), Some(&HistoryWrite::Expire(cutoff)));
    assert_kept(&h, &writes, now, cutoff);
    // Expiring everything leaves no habit at all, and nothing learned.
    h.picked("git", &[0], 0, now);
    assert!(!h.picks.is_empty());
    h.expire(now, now);
    assert!(h.picks.is_empty());
    assert!(
        h.rank("example", now, 20).is_empty(),
        "an expired place is not listed"
    );
    assert!(
        h.destinations()
            .iter()
            .all(|d| d.visits() == 0 && d.habit(now) == 0.0)
    );
}

/// Each destination's kept habit and counted visits are its visits in `writes` that began at
/// `from` or later, added up.
fn assert_kept(h: &History, writes: &[HistoryWrite], now: i64, from: i64) {
    for destination in h.destinations() {
        let pages: Vec<i64> = h
            .pages()
            .iter()
            .filter(|p| h.destinations()[p.destination].id == destination.id)
            .map(|p| p.id)
            .collect();
        let mut sum = 0.0;
        let mut counted = 0;
        for write in writes {
            if let HistoryWrite::Visit(v) = write
                && pages.contains(&v.url)
                && v.ts >= from
            {
                let kind = Kind::from_name(&v.kind).unwrap();
                sum += contribution(kind, v.dwell_ms, v.ts, now);
                counted += u32::from(kind.weight() > 0.0);
            }
        }
        assert_eq!(destination.visits(), counted, "{}", destination.prefix);
        assert!(close(destination.habit(now), sum), "{}", destination.prefix);
    }
}

#[test]
fn the_history_comes_back_from_the_store() {
    let dir = std::env::temp_dir().join(format!("renegade-nav-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("renegade.db");
    let mut h = History::open(Store::open(&path).unwrap().history().unwrap(), patterns());
    h.navigated(
        1,
        "https://git.example/someone/diskvibe",
        "tabs",
        Some("git.example"),
        Kind::Chosen,
        true,
        T0,
    );
    h.titled(1, "diskvibe");
    h.navigated(
        1,
        "https://git.example/someone/diskvibe/pulls",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + 40 * SECOND,
    );
    h.titled(1, "Pulls");
    h.navigated(
        2,
        "https://news.example/",
        "tabs",
        None,
        Kind::Link,
        true,
        T0,
    );
    h.close_all(T0 + 80 * SECOND);
    // What the address bar learned comes back too.
    for _ in 0..3 {
        h.picked("ne", &[0, 1], 1, T0 + 90 * SECOND);
    }
    let writer = Store::open(&path).unwrap().into_writer();
    writer.save_history(h.take_writes());
    drop(writer);
    // A habit kept wrong in the store (written by an older Renegade, say) is added up again.
    let mut wrong = h.destinations()[0].row();
    wrong.habit = 999.0;
    let writer = Store::open(&path).unwrap().into_writer();
    writer.save_history(vec![HistoryWrite::Destination(wrong)]);
    drop(writer);
    let store = Store::open(&path).unwrap();
    let mut again = History::open(store.history().unwrap(), patterns());
    let now = T0 + 2 * DAY;
    for (a, b) in again.destinations().iter().zip(h.destinations()) {
        assert_eq!((a.id, &a.prefix, a.visits()), (b.id, &b.prefix, b.visits()));
        assert!(close(a.habit(now), b.habit(now)), "{}", a.prefix);
    }
    assert_eq!(again.pages(), h.pages());
    assert_eq!(again.pages()[1].title, "Pulls");
    assert_eq!(again.picks, h.picks);
    assert_eq!(again.demotes, h.demotes);
    assert_eq!(again.texts, h.texts);
    // New pages and destinations get ids of their own.
    again.navigated(
        1,
        "https://other.example/",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + DAY,
    );
    again.closed(1, T0 + DAY + SECOND);
    let writer = store.into_writer();
    writer.save_history(again.take_writes());
    drop(writer);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.history().unwrap().destinations.len(), 3);
    assert_eq!(store.visits(1).unwrap().len(), 2);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_forgotten_site_leaves_the_history() {
    let mut h = history();
    visit(&mut h, "https://a.example/", Kind::Link, T0, 40);
    visit(&mut h, "https://a.example/x", Kind::Link, T0, 40);
    visit(&mut h, "https://b.example/", Kind::Link, T0, 40);
    h.navigated(
        2,
        "https://a.example/open",
        "tabs",
        None,
        Kind::Link,
        true,
        T0,
    );
    h.picked("a", &[0], 0, T0);
    h.take_writes();
    h.forget_site("a.example");
    let a = destination(&h, "a.example").clone();
    assert_eq!((a.visits(), a.habit(T0)), (0, 0.0));
    assert!(h.picks.is_empty(), "what the address bar learned goes too");
    assert_eq!(h.take_writes(), [HistoryWrite::Forget(a.id)]);
    // The address bar no longer lists it, by its address or by a page's.
    assert_eq!(ranked(&h, "a.example", T0), Vec::<String>::new());
    assert_eq!(ranked(&h, "example", T0), ["b.example"]);
    // The visit in progress there is dropped, not written.
    h.closed(2, T0 + 60 * SECOND);
    assert!(h.take_writes().is_empty());
    // Another site keeps its history; a page visited again starts afresh.
    assert_eq!(destination(&h, "b.example").visits(), 1);
    visit(&mut h, "https://a.example/", Kind::Link, T0 + DAY, 40);
    let again = visits(&h.take_writes());
    assert_eq!(
        again,
        [("https://a.example/".into(), "link".into(), 40_000)]
    );
    assert_eq!(destination(&h, "a.example").visits(), 1);
    assert_eq!(ranked(&h, "a.example", T0 + DAY), ["a.example"]);
}

// Ranking (docs/specs/tabs-and-omnibox.md, Score and Acceptance).

/// The prefixes of the rows for `input`, best first.
fn ranked(history: &History, input: &str, now: i64) -> Vec<String> {
    let rows = history.rank(input, now, 20);
    let prefix = |row: &Row| history.destinations()[row.destination].prefix.clone();
    rows.iter().map(prefix).collect()
}

/// The bug this ranking fixes (the spec's "The bug we are fixing"), written first: 200 visits over
/// 60 days to a repository, and one 3-second visit yesterday, typed even, to a page of another
/// site whose address also says `diskvibe`. The repository is row one, for the whole name and for
/// a part of it; the one-off, if shown, is below it.
#[test]
fn diskvibe() {
    let mut h = history();
    let now = T0 + 60 * DAY;
    for n in 0..200 {
        let page = ["", "/issues", "/pulls", "/blob/main/src/lib.rs"][n as usize % 4];
        let url = format!("https://git.example/someone/diskvibe{page}");
        visit(&mut h, &url, Kind::Link, T0 + n * 60 * DAY / 200, 40);
    }
    let one_off = "https://blog.example/2026/why-diskvibe-is-fast";
    visit(&mut h, one_off, Kind::Chosen, now - DAY, 3);
    for input in ["diskvibe", "disk", "DiskVibe", " diskvibe "] {
        let rows = ranked(&h, input, now);
        assert_eq!(
            rows[0], "git.example/someone/diskvibe",
            "{input:?}: {rows:?}"
        );
        assert!(
            rows[1..].iter().all(|r| r == "blog.example"),
            "{input:?}: {rows:?}"
        );
    }
}

#[test]
fn every_word_must_match_but_the_text_only_decides_who_is_eligible() {
    let mut h = history();
    let now = T0 + DAY;
    visit(&mut h, "https://news.example/world", Kind::Link, T0, 40);
    h.navigated(
        1,
        "https://cafe.example/menu",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + 60 * SECOND,
    );
    h.titled(1, "Crème brûlée — the menu");
    h.closed(1, T0 + 100 * SECOND);
    assert_eq!(ranked(&h, "news world", now), ["news.example"]);
    assert_eq!(ranked(&h, "news menu", now), Vec::<String>::new());
    // Accents and case do not matter, on either side.
    assert_eq!(ranked(&h, "creme BRULEE", now), ["cafe.example"]);
    assert_eq!(ranked(&h, "brûlée", now), ["cafe.example"]);
    assert_eq!(ranked(&h, "", now), Vec::<String>::new());
    assert_eq!(ranked(&h, "   ", now), Vec::<String>::new());
    // Forty pages of one repository are one row.
    for n in 0..40 {
        let url = format!("https://git.example/someone/diskvibe/blob/main/f{n}.rs");
        visit(&mut h, &url, Kind::Link, T0 + n * SECOND * 60, 40);
    }
    assert_eq!(
        ranked(&h, "diskvibe", now),
        ["git.example/someone/diskvibe"]
    );
    assert_eq!(ranked(&h, "f17", now), ["git.example/someone/diskvibe"]);
}

#[test]
fn a_match_bonus_never_beats_a_habit() {
    let mut h = history();
    let now = T0 + 30 * DAY;
    // Daily: matched inside a word of a title. Once, a month ago: the host starts with the input.
    for n in 0..30 {
        h.navigated(
            1,
            "https://daily.example/",
            "tabs",
            None,
            Kind::Link,
            true,
            T0 + n * DAY,
        );
        h.titled(1, "The weeklyroundup");
        h.closed(1, T0 + n * DAY + 40 * SECOND);
    }
    visit(&mut h, "https://roundup.example/", Kind::Chosen, T0, 60);
    assert_eq!(
        ranked(&h, "roundup", now),
        ["daily.example", "roundup.example"]
    );
    // Between two places used alike, the better match goes first.
    let mut h = history();
    for prefix in ["https://myroundup.example/", "https://roundup.example/"] {
        visit(&mut h, prefix, Kind::Link, T0, 40);
        visit(&mut h, &format!("{prefix}x"), Kind::Link, T0, 40);
    }
    assert_eq!(
        ranked(&h, "roundup", now),
        ["roundup.example", "myroundup.example"]
    );
}

#[test]
fn a_habitual_place_the_input_names_beats_a_busier_loose_match() {
    let mut h = history();
    let now = T0 + 30 * DAY;
    // Daily, with "play" in a page's address; twice, the host starts with "play".
    for n in 0..30 {
        let url = format!("https://videos.example/playlist?list={n}");
        visit(&mut h, &url, Kind::Link, T0 + n * DAY, 40);
    }
    visit(&mut h, "https://play.example/console", Kind::Link, T0, 40);
    visit(
        &mut h,
        "https://play.example/console/app",
        Kind::Link,
        T0,
        40,
    );
    assert_eq!(ranked(&h, "play", now), ["play.example", "videos.example"]);
}

#[test]
fn a_learned_pick_beats_more_raw_habit() {
    let mut h = history();
    let now = T0 + 10 * DAY;
    for n in 0..6 {
        visit(
            &mut h,
            "https://gizmo.example/",
            Kind::Link,
            T0 + n * DAY,
            40,
        );
    }
    visit(&mut h, "https://git.example/a/b", Kind::Chosen, T0, 40);
    visit(
        &mut h,
        "https://git.example/a/b",
        Kind::Chosen,
        T0 + DAY,
        40,
    );
    let gizmo = destination(&h, "gizmo.example").clone();
    let ab = destination(&h, "git.example/a/b").clone();
    assert!(gizmo.habit(now) > ab.habit(now));
    assert_eq!(ranked(&h, "gi", now), ["gizmo.example", "git.example/a/b"]);
    let index = |h: &History, prefix: &str| {
        let mut all = h.destinations().iter();
        all.position(|d| d.prefix == prefix).unwrap()
    };
    let (g, a) = (index(&h, "gizmo.example"), index(&h, "git.example/a/b"));
    h.picked("gi", &[g, a], a, now);
    h.picked("gi", &[g, a], a, now);
    assert_eq!(ranked(&h, "gi", now), ["git.example/a/b", "gizmo.example"]);
    // A pick counts for the inputs that start with it, and for those it starts with.
    assert_eq!(ranked(&h, "git", now)[0], "git.example/a/b");
    assert_eq!(ranked(&h, "g", now)[0], "git.example/a/b");
    // Not for an input that only shares a part of it.
    assert_eq!(ranked(&h, "example", now)[0], "gizmo.example");
    // Picks fade with a 90-day half-life, habit with a 30-day one: a year on, both have faded,
    // the habit more.
    let later = now + 400 * DAY;
    assert_eq!(
        ranked(&h, "gi", later),
        ["git.example/a/b", "gizmo.example"]
    );
}

#[test]
fn skipping_row_one_three_times_demotes_it() {
    let mut h = history();
    let now = T0 + 40 * DAY;
    for n in 0..40 {
        visit(
            &mut h,
            "https://reader.example/",
            Kind::Link,
            T0 + n * DAY,
            40,
        );
    }
    visit(&mut h, "https://recipes.example/", Kind::Link, T0, 40);
    visit(
        &mut h,
        "https://recipes.example/soup",
        Kind::Link,
        T0 + DAY,
        40,
    );
    let index = |h: &History, prefix: &str| {
        let mut all = h.destinations().iter();
        all.position(|d| d.prefix == prefix).unwrap()
    };
    let (reader, recipes) = (index(&h, "reader.example"), index(&h, "recipes.example"));
    for _ in 0..2 {
        h.picked("re", &[reader, recipes], recipes, now);
    }
    assert_eq!(ranked(&h, "re", now), ["reader.example", "recipes.example"]);
    h.picked("re", &[reader, recipes], recipes, now);
    assert_eq!(ranked(&h, "re", now), ["recipes.example", "reader.example"]);
    // For that input and what starts with it, not for shorter ones.
    assert_eq!(ranked(&h, "rec", now)[0], "recipes.example");
    assert_eq!(ranked(&h, "r", now)[0], "reader.example");
    // Picking row one is no skip.
    let mut h = history();
    visit(&mut h, "https://reader.example/", Kind::Link, T0, 40);
    visit(&mut h, "https://reader.example/b", Kind::Link, T0, 40);
    let only = index(&h, "reader.example");
    for _ in 0..5 {
        h.picked("re", &[only], only, now);
    }
    assert_eq!(ranked(&h, "re", now), ["reader.example"]);
}

#[test]
fn a_one_off_is_never_completed_inline() {
    let mut h = history();
    let now = T0 + DAY;
    visit(
        &mut h,
        "https://www.diskvibe.example/x",
        Kind::Chosen,
        T0,
        60,
    );
    assert_eq!(h.rank("disk", now, 20)[0].inline, None);
    visit(
        &mut h,
        "https://diskvibe.example/y",
        Kind::Link,
        T0 + SECOND * 90,
        60,
    );
    let rows = h.rank("disk", now, 20);
    assert_eq!(rows[0].inline.as_deref(), Some("diskvibe.example"));
    // Only what the destination's address starts with is completed.
    assert_eq!(h.rank("vibe", now, 20)[0].inline, None);
    let inline = |input: &str| h.rank(input, now, 20)[0].inline.clone();
    assert_eq!(inline("www.disk").as_deref(), Some("diskvibe.example"));
    assert_eq!(inline("https://diskv").as_deref(), Some("diskvibe.example"));
    assert_eq!(inline("disk vibe"), None);
}

/// The spec's speed bound, on a history of 100,000 visits to some 30,000 pages of 3,000 sites.
#[test]
fn a_hundred_thousand_visits_rank_in_under_ten_milliseconds() {
    let mut h = history();
    let words = [
        "alpha", "brook", "cedar", "delta", "ember", "fjord", "grove", "harbor",
    ];
    for n in 0..100_000i64 {
        let site = n * 7919 % 3_000;
        let page = n / 3_000 % 10;
        let word = words[(site % 8) as usize];
        let url = format!("https://site{site}.example/{word}/page{page}");
        let at = T0 + n * 300 * SECOND;
        let tab = 1 + (n % 5) as u64;
        h.navigated(tab, &url, "tabs", None, Kind::Link, true, at);
        let title = format!(
            "{} {} page {page} of site {site}",
            words[(site % 8) as usize],
            words[(page % 8) as usize]
        );
        h.titled(tab, &title);
        h.closed(tab, at + (n % 60) * SECOND);
    }
    assert!(h.pages().len() >= 29_000, "{}", h.pages().len());
    let now = T0 + 100_000 * 300 * SECOND;
    for input in ["site12", "cedar", "page 4 grove", "harbor of", "s", "zzz"] {
        // The best of five: another program busy on this machine is no measure of the ranking.
        let runs = (0..5).map(|_| {
            let start = std::time::Instant::now();
            h.rank(input, now, 20);
            start.elapsed()
        });
        let took = runs.min().unwrap();
        assert!(took.as_millis() < 10, "{input:?}: {took:?}");
    }
}

// The list (docs/specs/tabs-and-omnibox.md, The list).

/// A short history: a repository used daily, two more of its code host, and a page elsewhere.
fn daily_history() -> History {
    let mut h = history();
    for n in 0..10 {
        visit(
            &mut h,
            "https://git.example/me/diskvibe",
            Kind::Link,
            T0 + n * DAY,
            40,
        );
        visit(
            &mut h,
            "https://git.example/me/disktool/issues",
            Kind::Link,
            T0 + n * DAY,
            30,
        );
        visit(
            &mut h,
            "https://git.example/you/diskette",
            Kind::Link,
            T0 + n * DAY,
            20,
        );
    }
    h.navigated(
        1,
        "https://git.example/me/diskvibe",
        "tabs",
        None,
        Kind::Link,
        true,
        T0 + 11 * DAY,
    );
    h.titled(1, "me/diskvibe: the fast disk");
    h.closed(1, T0 + 11 * DAY + 40 * SECOND);
    visit(
        &mut h,
        "http://localhost:8000/disk.html",
        Kind::Link,
        T0,
        40,
    );
    visit(
        &mut h,
        "http://localhost:8000/disk.html",
        Kind::Link,
        T0 + DAY,
        40,
    );
    h
}

fn urls(list: &List) -> Vec<String> {
    list.items.iter().map(|item| item.url.clone()).collect()
}

#[test]
fn the_list_has_the_best_destination_then_two_a_site() {
    let h = daily_history();
    let now = T0 + 12 * DAY;
    // Three repositories of one site: two rows, then the other site.
    let list = h.list("disk", now, 8);
    assert_eq!(
        urls(&list),
        [
            "https://git.example/me/diskvibe",
            "https://git.example/me/disktool",
            "http://localhost:8000/",
        ]
    );
    // An input that names the site shows them all.
    let list = h.list("git disk", now, 8);
    assert_eq!(list.items.len(), 3);
    // Row one's own page gives its title; a destination never visited at its root is titled by
    // its name; one only ever on http goes there on http.
    assert_eq!(
        h.list("diskvibe", now, 8).items[0].title,
        "me/diskvibe: the fast disk"
    );
    assert_eq!(h.list("disktool", now, 8).items[0].title, "disktool");
    // A site only ever visited at `www.` goes there.
    let mut www = history();
    visit(
        &mut www,
        "https://www.iana.example/help",
        Kind::Link,
        T0,
        40,
    );
    assert_eq!(
        www.list("iana", now, 8).items[0].url,
        "https://www.iana.example/"
    );
    // Never more rows than asked.
    assert_eq!(h.list("disk", now, 2).items.len(), 2);
    // Nothing typed, nothing listed.
    assert_eq!(h.list("  ", now, 8), List::default());
}

#[test]
fn inline_completion_adds_what_row_one_has_past_the_input() {
    let h = daily_history();
    let now = T0 + 12 * DAY;
    assert_eq!(
        h.list("git.example/me/dis", now, 8).inline.as_deref(),
        Some("kvibe")
    );
    assert_eq!(
        h.list("https://www.git.ex", now, 8).inline.as_deref(),
        Some("ample/me/diskvibe")
    );
    // Row one's prefix does not start with the input: nothing to add.
    assert_eq!(h.list("disk", now, 8).inline, None);
    // A one-off is never completed.
    let mut once = history();
    visit(&mut once, "https://diskvibe.example/", Kind::Chosen, T0, 60);
    assert_eq!(once.list("disk", now, 8).inline, None);
}

/// A visit to `url` of `seconds`, in `persona`.
fn visit_as(h: &mut History, persona: &str, url: &str, at: i64, seconds: i64) {
    h.navigated(1, url, persona, None, Kind::Link, true, at);
    h.closed(1, at + seconds * SECOND);
}

#[test]
fn a_place_used_in_two_personas_has_a_row_for_each() {
    let mut h = history();
    let mail = "https://mail.example/inbox";
    for n in 0..3 {
        visit_as(&mut h, "tabs", mail, T0 + n * DAY, 40);
    }
    visit_as(&mut h, "work", mail, T0, 40);
    visit_as(&mut h, "work", mail, T0 + DAY, 40);
    // Once in a third persona: no habit there, no row.
    visit_as(&mut h, "home", mail, T0 + 2 * DAY, 40);
    let now = T0 + 3 * DAY;
    let rows: Vec<Option<String>> = (h.list("mail", now, 8).items.iter())
        .map(|item| item.persona.clone())
        .collect();
    // Most used first.
    assert_eq!(rows, [Some("tabs".into()), Some("work".into())]);
    // Used in one persona only: one row, as before.
    let mut one = history();
    visit_as(&mut one, "work", mail, T0, 40);
    visit_as(&mut one, "work", mail, T0 + DAY, 40);
    let items = one.list("mail", now, 8).items;
    assert!(matches!(&items[..], [Item { persona: None, .. }]));
    // The visits keep their persona in the store; expired, they leave its count.
    let writes = h.take_writes();
    let personas: Vec<&str> = (writes.iter())
        .filter_map(|w| match w {
            HistoryWrite::Visit(v) => Some(v.persona.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(personas, ["tabs", "tabs", "tabs", "work", "work", "home"]);
    h.expire(T0 + 1, now);
    assert_eq!(h.habitual_in(0), ["tabs"]);
}

#[test]
fn a_place_removed_or_never_suggested_is_not_listed() {
    let mut h = history();
    for n in 0..3 {
        visit(
            &mut h,
            "https://git.example/a/b",
            Kind::Link,
            T0 + n * DAY,
            40,
        );
        visit(
            &mut h,
            "https://gizmo.example/",
            Kind::Link,
            T0 + n * DAY,
            40,
        );
        visit(
            &mut h,
            "https://gift.example/",
            Kind::Link,
            T0 + n * DAY,
            40,
        );
    }
    let now = T0 + 3 * DAY;
    assert_eq!(ranked(&h, "gi", now).len(), 3);
    // Shift+Delete: that place leaves the history for good, its visits with it.
    let gizmo = (h.destinations().iter())
        .position(|d| d.prefix == "gizmo.example")
        .unwrap();
    h.take_writes();
    h.forget(gizmo);
    let id = h.destinations()[gizmo].id;
    assert_eq!(h.take_writes(), [HistoryWrite::Forget(id)]);
    assert!(!ranked(&h, "gi", now).contains(&"gizmo.example".to_owned()));
    // "Never suggest this site": its places are not listed, until it is allowed again; its
    // history is kept.
    h.never_suggest("gift.example", true);
    assert_eq!(h.never_suggested(), ["gift.example"]);
    assert!(!ranked(&h, "gift", now).contains(&"gift.example".to_owned()));
    h.never_suggest("gift.example", false);
    assert_eq!(ranked(&h, "gift", now), ["gift.example"]);
    // Expiring later takes nothing out of it again, once it is visited anew.
    visit(&mut h, "https://gizmo.example/", Kind::Link, now, 40);
    visit(&mut h, "https://gizmo.example/x", Kind::Link, now, 40);
    h.expire(T0 + 3 * DAY - 1, now);
    assert_eq!(h.destinations()[gizmo].visits(), 2);
}

#[test]
fn the_latest_page_of_a_site_and_its_persona() {
    let mut h = history();
    visit_as(&mut h, "work", "https://a.example/x", T0, 30);
    visit_as(&mut h, "home", "https://a.example/y", T0 + 100 * SECOND, 30);
    visit_as(&mut h, "work", "https://b.example/", T0 + 200 * SECOND, 30);
    let a = destination(&h, "a.example").site.clone();
    assert_eq!(
        h.latest_page(&a),
        Some(("https://a.example/y", Some("home")))
    );
    assert_eq!(h.latest_page("nowhere.example"), None);
    // A visit in progress counts before it ends.
    h.navigated(
        2,
        "https://a.example/z",
        "play",
        None,
        Kind::Link,
        true,
        T0 + 300 * SECOND,
    );
    assert_eq!(
        h.latest_page(&a),
        Some(("https://a.example/z", Some("play")))
    );
}

#[test]
fn the_sites_of_a_persona_with_their_last_visit() {
    let mut h = history();
    visit_as(&mut h, "work", "https://a.example/x", T0, 30);
    visit_as(&mut h, "work", "https://a.example/y", T0 + 100 * SECOND, 30);
    visit_as(&mut h, "home", "https://b.example/", T0, 30);
    let a = destination(&h, "a.example").site.clone();
    let sites = h.sites_in("work");
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].0, a);
    assert_eq!(sites[0].1, T0 + 100 * SECOND);
    assert!(h.sites_in("nobody").is_empty());
}

#[test]
fn an_imported_visit_counts_once_decayed_from_when_it_was_made() {
    let mut h = history();
    let day = 24 * 3600 * SECOND;
    h.imported("https://a.example/x", "A page", "tabs", T0 - 10 * day, T0);
    let a = destination(&h, "a.example").clone();
    assert_eq!(a.visits(), 1);
    let fresh = contribution(Kind::Link, IMPORTED_DWELL_MS, T0, T0);
    assert!(
        a.habit(T0) > 0.0 && a.habit(T0) < fresh,
        "older than a visit made now"
    );
    let writes = h.take_writes();
    assert!(
        writes.iter().any(
            |w| matches!(w, HistoryWrite::Visit(v) if v.ts == T0 - 10 * day && v.kind == "link")
        )
    );
    assert!(
        writes
            .iter()
            .any(|w| matches!(w, HistoryWrite::Url(u) if u.title == "A page"))
    );
    assert!(h.open.is_empty());
}

#[test]
fn the_new_tab_page_lists_recent_pages_and_frequent_places() {
    let mut h = history();
    visit(&mut h, "https://news.example/a", Kind::Chosen, T0, 60);
    visit(&mut h, "https://news.example/b", Kind::Link, T0 + DAY, 60);
    visit(
        &mut h,
        "https://git.example/me/repo/",
        Kind::Chosen,
        T0 + 2 * DAY,
        60,
    );
    visit(
        &mut h,
        "https://git.example/me/repo/",
        Kind::Chosen,
        T0 + 3 * DAY,
        60,
    );
    visit(
        &mut h,
        "https://shop.example/",
        Kind::Link,
        T0 + 4 * DAY,
        60,
    );
    let now = T0 + 4 * DAY + 60 * SECOND;
    let recent: Vec<&str> = h.recent(3).iter().map(|p| p.url.as_str()).collect();
    assert_eq!(
        recent,
        [
            "https://shop.example/",
            "https://git.example/me/repo/",
            "https://news.example/b"
        ]
    );
    let frequent: Vec<String> = h.frequent(now, 2).into_iter().map(|(url, _)| url).collect();
    assert_eq!(
        frequent,
        ["https://git.example/me/repo", "https://news.example/"]
    );
    // Never suggested, or forgotten: in neither list.
    h.never_suggest("shop.example", true);
    let index = h
        .destinations()
        .iter()
        .position(|d| d.site == "git.example")
        .unwrap();
    h.forget(index);
    let recent: Vec<&str> = h.recent(9).iter().map(|p| p.url.as_str()).collect();
    assert_eq!(recent, ["https://news.example/b", "https://news.example/a"]);
    let frequent: Vec<String> = h.frequent(now, 9).into_iter().map(|(url, _)| url).collect();
    assert_eq!(frequent, ["https://news.example/"]);
}
