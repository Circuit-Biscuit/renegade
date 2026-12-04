//! History, destinations and habit (docs/specs/tabs-and-omnibox.md): what the address bar ranks.
//!
//! Every visit to a web page is recorded with how it began (its [`Kind`]) and how long the page
//! showed. Pages are grouped into **destinations**, the places a user thinks of as one thing (a
//! repository, a document, a site), and each destination keeps its **habit**: the visits' weights,
//! times their dwell, decayed with a 30-day half-life. The habit is kept up to date as each visit
//! ends, so ranking never adds up visits. Times are milliseconds since 1970.
//!
//! [`History`] lives in memory: the destinations and pages (loaded from the store at start), each
//! tab's visit in progress, and what each counted visit gave its destination, so that a visit past
//! the history's keeping period ([`History::expire`]) can be taken out of the habit again. At start
//! every habit is added up anew from the visits the store kept. What changed is handed to the
//! store by [`History::take_writes`].
#![forbid(unsafe_code)]

mod list;
mod rank;

pub use list::{Item, List};
use rank::Pick;
pub use rank::Row;
use renegade_store::{DestinationRow, HistoryWrite, StoredHistory, UrlRow, VisitRow};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use url::Url;

/// How a visit began, which sets its weight in the habit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Picked from the address bar, typed, or opened from a bookmark.
    Chosen,
    /// Followed a link. ponytail: back and forward count as links too.
    Link,
    /// A tab that came back at start.
    Restored,
    /// Reloaded with the reload button.
    Reload,
    /// Left within a second by a navigation nobody asked for: a redirect hop.
    Hop,
    /// In a tab that never showed while the page was there.
    Background,
}

const KINDS: [Kind; 6] = [
    Kind::Chosen,
    Kind::Link,
    Kind::Restored,
    Kind::Reload,
    Kind::Hop,
    Kind::Background,
];

impl Kind {
    pub fn weight(self) -> f64 {
        match self {
            Kind::Chosen => 2.0,
            Kind::Link => 1.0,
            Kind::Restored | Kind::Reload => 0.3,
            Kind::Hop | Kind::Background => 0.0,
        }
    }

    /// Its name in the store.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Chosen => "chosen",
            Kind::Link => "link",
            Kind::Restored => "restored",
            Kind::Reload => "reload",
            Kind::Hop => "hop",
            Kind::Background => "background",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        KINDS.into_iter().find(|kind| kind.name() == name)
    }
}

const DAY_MS: f64 = 86_400_000.0;

/// The habit's half-life, in days.
const HALF_LIFE_DAYS: f64 = 30.0;

/// A page left sooner than this by a navigation nobody asked for was a redirect hop.
const HOP_MS: i64 = 1_000;

/// What a page's time on screen makes of a visit: 0.2 under five seconds, 1.0 from thirty
/// seconds, linear between. A page opened and closed at once barely counts.
pub fn dwell(ms: i64) -> f64 {
    let seconds = ms as f64 / 1000.0;
    if seconds < 5.0 {
        0.2
    } else if seconds >= 30.0 {
        1.0
    } else {
        0.2 + 0.8 * (seconds - 5.0) / 25.0
    }
}

/// What is left of 1 after `age_ms` with a half-life of `days` (none of a clock that went back).
fn fade(age_ms: i64, days: f64) -> f64 {
    0.5f64.powf(age_ms.max(0) as f64 / (days * DAY_MS))
}

/// What is left of a habit after `age_ms`.
fn decay(age_ms: i64) -> f64 {
    fade(age_ms, HALF_LIFE_DAYS)
}

/// One visit's part of its destination's habit at `now`: weight × dwell × decay.
pub fn contribution(kind: Kind, dwell_ms: i64, ts: i64, now: i64) -> f64 {
    kind.weight() * dwell(dwell_ms) * decay(now - ts)
}

/// How the `destinations` pack groups a well-known site's pages: host → path segments.
#[derive(Clone, Debug, Default)]
pub struct Patterns {
    segments: HashMap<String, usize>,
}

#[derive(Deserialize)]
struct Pack {
    sites: Vec<PackSite>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackSite {
    hosts: Vec<String>,
    segments: usize,
}

impl Patterns {
    /// The pack's `sites`; anything else in it is ignored, a site entry with an unknown field is
    /// refused (a typo would otherwise group nothing).
    pub fn from_pack(json: &str) -> Result<Self, serde_json::Error> {
        let pack: Pack = serde_json::from_str(json)?;
        let segments = pack
            .sites
            .into_iter()
            .flat_map(|site| site.hosts.into_iter().map(move |h| (h, site.segments)))
            .collect();
        Ok(Self { segments })
    }

    /// The destination of a web page: its prefix (host without `www.`, a port if any, and as many
    /// path segments as the pack says for that host: none for other hosts) and its name (the last
    /// of those segments, or the host). `None` for anything but `http` and `https`.
    ///
    /// ponytail: a host the pack does not name is one destination; the spec's refinement (host and
    /// first segment, for a host with many heavily visited parts) comes when ranking shows it.
    pub fn destination(&self, url: &Url) -> Option<(String, String)> {
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host = url.host_str()?;
        let host = host.strip_prefix("www.").unwrap_or(host);
        let mut prefix = host.to_owned();
        if let Some(port) = url.port() {
            prefix.push_str(&format!(":{port}"));
        }
        let mut name = host.to_owned();
        let segments = self.segments.get(host).copied().unwrap_or(0);
        let path = url.path_segments().into_iter().flatten();
        for segment in path.filter(|s| !s.is_empty()).take(segments) {
            prefix.push('/');
            prefix.push_str(segment);
            name = segment.to_owned();
        }
        Some((prefix, name))
    }
}

/// A place the user thinks of as one thing, with its habit.
#[derive(Clone, Debug, PartialEq)]
pub struct Destination {
    pub id: i64,
    pub prefix: String,
    pub name: String,
    pub site: String,
    /// The habit as it stood at `habit_ts`.
    habit: f64,
    habit_ts: i64,
    /// Visits that counted (a weight above 0).
    visits: u32,
    /// Those visits by persona: (index into [`History`]'s personas, count).
    by_persona: Vec<(usize, u32)>,
}

impl Destination {
    /// The habit at `now`. One visit is not a habit: a destination with a single counted visit
    /// keeps a quarter of it (the one-off rule).
    pub fn habit(&self, now: i64) -> f64 {
        let habit = self.habit * decay(now - self.habit_ts);
        if self.visits == 1 {
            habit * 0.25
        } else {
            habit
        }
    }

    /// The visits that counted towards its habit.
    pub fn visits(&self) -> u32 {
        self.visits
    }

    /// One more (or one fewer) counted visit in `persona`.
    fn count(&mut self, persona: usize, more: bool) {
        let at = self.by_persona.iter().position(|(p, _)| *p == persona);
        let at = at.unwrap_or_else(|| {
            self.by_persona.push((persona, 0));
            self.by_persona.len() - 1
        });
        let count = &mut self.by_persona[at].1;
        *count = if more {
            *count + 1
        } else {
            count.saturating_sub(1)
        };
    }

    fn row(&self) -> DestinationRow {
        DestinationRow {
            id: self.id,
            prefix: self.prefix.clone(),
            name: self.name.clone(),
            site: self.site.clone(),
            habit: self.habit,
            habit_ts: self.habit_ts,
            visits: self.visits,
        }
    }
}

/// A page visited: its address without the fragment, its last title, and its destination (an
/// index into [`History::destinations`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub destination: usize,
}

/// A tab's visit in progress.
struct Open {
    page: usize,
    /// The persona the tab is in (an index into [`History`]'s personas).
    persona: usize,
    ts: i64,
    kind: Kind,
    /// Time shown before `shown_since`.
    shown_ms: i64,
    /// Showing since then.
    shown_since: Option<i64>,
    ever_shown: bool,
}

/// What a counted visit gave its destination's habit: weight × dwell, when it began.
struct Spent {
    ts: i64,
    destination: usize,
    persona: usize,
    base: f64,
}

/// The time an imported visit counts as shown.
pub const IMPORTED_DWELL_MS: i64 = 30_000;

#[derive(Default)]
pub struct History {
    patterns: Patterns,
    destinations: Vec<Destination>,
    by_prefix: HashMap<String, usize>,
    pages: Vec<Page>,
    by_url: HashMap<String, usize>,
    /// When each page was last visited (as `pages`): an expiry takes the pages with no visit
    /// left out of `by_url`, as the store deletes them.
    last: Vec<i64>,
    /// Each destination's page visited last (or, after a start, stored last).
    latest: Vec<usize>,
    /// What each destination may be found by, lower case and without accents: its name, its
    /// prefix, its pages' addresses and the titles they had. ponytail: a page's earlier titles
    /// stay until the next start; nothing is ever taken out until Scrub (M4) removes history.
    texts: Vec<String>,
    /// What the address bar learned: destinations picked for an input.
    picks: Vec<Pick>,
    /// How often a destination shown first for an input was passed over, by (input, destination).
    demotes: HashMap<(String, usize), u32>,
    /// Each tab's visit in progress, by the tab's id.
    open: HashMap<u64, Open>,
    /// The personas visits were made in, by id, in the order first seen.
    personas: Vec<String>,
    /// Sites the user asked never to be suggested: their destinations are never ranked.
    never: HashSet<String>,
    /// Every counted visit kept, for [`History::expire`]. ponytail: 16 bytes a visit in memory
    /// (a 90-day history is some tens of thousands); kept for ever when the history is.
    spent: Vec<Spent>,
    writes: Vec<HistoryWrite>,
}

impl History {
    /// The history the store kept, grouped with `patterns` from now on (pages keep the
    /// destination they were given). Each destination's habit is added up again from the visits
    /// kept, whatever the store said it was.
    pub fn open(stored: StoredHistory, patterns: Patterns) -> Self {
        let mut history = Self {
            patterns,
            ..Self::default()
        };
        let mut index = HashMap::new();
        for row in stored.destinations {
            index.insert(row.id, history.destinations.len());
            history
                .by_prefix
                .insert(row.prefix.clone(), history.destinations.len());
            history.texts.push(rank::text(&row.name, &row.prefix));
            history.latest.push(usize::MAX);
            history.destinations.push(Destination {
                id: row.id,
                prefix: row.prefix,
                name: row.name,
                site: row.site,
                habit: row.habit,
                habit_ts: row.habit_ts,
                visits: row.visits,
                by_persona: Vec::new(),
            });
        }
        for row in stored.urls {
            // The store's foreign key keeps every page in a destination.
            let Some(&destination) = index.get(&row.destination) else {
                continue;
            };
            history.by_url.insert(row.url.clone(), history.pages.len());
            rank::add_page(&mut history.texts[destination], &row.url, &row.title);
            history.latest[destination] = history.pages.len();
            history.last.push(0);
            history.pages.push(Page {
                id: row.id,
                url: row.url,
                title: row.title,
                destination,
            });
        }
        // As of the last visit kept: no visit is younger, so none is decayed backwards.
        let as_of = stored.visits.iter().map(|v| v.ts).max().unwrap_or(0);
        for destination in &mut history.destinations {
            destination.habit = 0.0;
            destination.habit_ts = as_of;
            destination.visits = 0;
            destination.by_persona.clear();
        }
        let pages: HashMap<i64, usize> = (history.pages.iter())
            .map(|page| (page.id, page.destination))
            .collect();
        let page_index: HashMap<i64, usize> = (history.pages.iter().enumerate())
            .map(|(index, page)| (page.id, index))
            .collect();
        for visit in &stored.visits {
            if let Some(&page) = page_index.get(&visit.url) {
                history.last[page] = history.last[page].max(visit.ts);
            }
        }
        for visit in stored.visits {
            let (Some(&destination), Some(kind)) =
                (pages.get(&visit.url), Kind::from_name(&visit.kind))
            else {
                continue;
            };
            let base = kind.weight() * dwell(visit.dwell_ms);
            if base > 0.0 {
                let persona = history.persona(&visit.persona);
                let kept = &mut history.destinations[destination];
                kept.habit += base * decay(as_of - visit.ts);
                kept.visits += 1;
                kept.count(persona, true);
                let ts = visit.ts;
                history.spent.push(Spent {
                    ts,
                    destination,
                    persona,
                    base,
                });
            }
        }
        for row in stored.picks {
            if let Some(&destination) = index.get(&row.destination) {
                history.picks.push(Pick {
                    prefix: row.prefix,
                    destination,
                    score: row.score,
                    ts: row.ts,
                });
            }
        }
        for row in stored.demotes {
            if let Some(&destination) = index.get(&row.destination) {
                history.demotes.insert((row.prefix, destination), row.count);
            }
        }
        history
    }

    pub fn destinations(&self) -> &[Destination] {
        &self.destinations
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// The name of the place `url` belongs to (a repository's name, a site's host): what a trail
    /// of tabs that started there is called.
    pub fn place_name(&self, url: &str) -> Option<String> {
        let url = Url::parse(url).ok()?;
        self.patterns.destination(&url).map(|(_, name)| name)
    }

    /// Tab `tab` is at `url` now, in `persona`: its visit in progress ends and, for a web page,
    /// one begins. `kind` is how this one began ([`Kind::Link`] unless the app itself sent the tab there);
    /// `site` is the page's registrable domain; `shown` whether the tab is showing.
    ///
    /// The same page again (another fragment, or the same address reported twice) is no new visit
    /// unless the app asked for it. A page left within a second by a link to another web page is
    /// a redirect hop: it counts for nothing, and the kind it began with passes to the page it led
    /// to.
    // ponytail: eight plain arguments, each said once at two call sites; a struct if more come.
    #[allow(clippy::too_many_arguments)]
    pub fn navigated(
        &mut self,
        tab: u64,
        url: &str,
        persona: &str,
        site: Option<&str>,
        mut kind: Kind,
        shown: bool,
        now: i64,
    ) {
        let target = Url::parse(url).ok().and_then(|mut url| {
            url.set_fragment(None);
            Some((self.patterns.destination(&url)?, url))
        });
        if let Some(open) = self.open.get(&tab)
            && kind == Kind::Link
            && target.as_ref().map(|(_, url)| url.as_str()) == Some(&self.pages[open.page].url)
        {
            return;
        }
        if let Some(old) = self.open.remove(&tab) {
            let hop = kind == Kind::Link && target.is_some() && now - old.ts < HOP_MS;
            if hop {
                kind = old.kind;
            }
            self.end(old, now, hop);
        }
        let Some(((prefix, name), url)) = target else {
            return;
        };
        let site = site.or(url.host_str()).unwrap_or_default().to_owned();
        let destination = self.destination(prefix, name, site);
        let page = self.page(url.as_str(), destination);
        self.latest[destination] = page;
        self.last[page] = self.last[page].max(now);
        let persona = self.persona(persona);
        self.open.insert(
            tab,
            Open {
                page,
                persona,
                ts: now,
                kind,
                shown_ms: 0,
                shown_since: shown.then_some(now),
                ever_shown: shown,
            },
        );
    }

    /// A visit another browser made to `url` at `ts`, imported at `now`: one `link` visit of
    /// `IMPORTED_DWELL_MS`, its habit decayed from `ts` as any other. ponytail: one visit a page
    /// (the other browser's last), whatever its count there; the count could weigh it.
    pub fn imported(&mut self, url: &str, title: &str, persona: &str, ts: i64, now: i64) {
        const TAB: u64 = u64::MAX;
        self.navigated(TAB, url, persona, None, Kind::Link, false, ts);
        self.titled(TAB, title);
        if let Some(mut open) = self.open.remove(&TAB) {
            open.shown_ms = IMPORTED_DWELL_MS;
            open.ever_shown = true;
            self.end(open, now, false);
        }
    }

    /// The tab's page has a title (kept, and written when its visit ends).
    pub fn titled(&mut self, tab: u64, title: &str) {
        if let Some(open) = self.open.get(&tab) {
            let page = &mut self.pages[open.page];
            title.clone_into(&mut page.title);
            rank::add_title(&mut self.texts[page.destination], title);
        }
    }

    /// The tab started or stopped showing: a page's dwell is the time it showed.
    pub fn shown(&mut self, tab: u64, shown: bool, now: i64) {
        let Some(open) = self.open.get_mut(&tab) else {
            return;
        };
        match (shown, open.shown_since) {
            (true, None) => {
                open.shown_since = Some(now);
                open.ever_shown = true;
            }
            (false, Some(since)) => {
                open.shown_ms += (now - since).max(0);
                open.shown_since = None;
            }
            _ => {}
        }
    }

    /// The tab closed: its visit ends.
    pub fn closed(&mut self, tab: u64, now: i64) {
        if let Some(open) = self.open.remove(&tab) {
            self.end(open, now, false);
        }
    }

    /// Every visit in progress ends (the app is closing).
    pub fn close_all(&mut self, now: i64) {
        let mut open: Vec<(u64, Open)> = self.open.drain().collect();
        open.sort_by_key(|(tab, _)| *tab);
        for (_, open) in open {
            self.end(open, now, false);
        }
    }

    /// The sites visited in persona `id`, each with its last counted visit kept: the storage
    /// manager's rows (docs/specs/site-data-and-vault.md).
    pub fn sites_in(&self, id: &str) -> Vec<(String, i64)> {
        let Some(persona) = self.personas.iter().position(|p| p == id) else {
            return Vec::new();
        };
        let mut sites: HashMap<&str, i64> = HashMap::new();
        for spent in self.spent.iter().filter(|s| s.persona == persona) {
            let site = &self.destinations[spent.destination].site;
            let last = sites.entry(site).or_default();
            *last = (*last).max(spent.ts);
        }
        let mut sites: Vec<(String, i64)> = (sites.into_iter())
            .map(|(site, ts)| (site.to_owned(), ts))
            .collect();
        sites.sort();
        sites
    }

    /// The page of `site` visited last, and the persona of the site's latest visit (one in
    /// progress first): what Upkeep's schedule loads in its hidden view (D148).
    pub fn latest_page(&self, site: &str) -> Option<(&str, Option<&str>)> {
        let of_site = |destination: usize| self.destinations[destination].site == site;
        let page = (0..self.pages.len())
            .filter(|&i| self.by_url.contains_key(&self.pages[i].url))
            .filter(|&i| of_site(self.pages[i].destination))
            .max_by_key(|&i| self.last[i])?;
        let open = self
            .open
            .values()
            .filter(|o| of_site(self.pages[o.page].destination));
        let spent = self.spent.iter().filter(|s| of_site(s.destination));
        let persona = (open.max_by_key(|o| o.ts).map(|o| o.persona))
            .or_else(|| spent.max_by_key(|s| s.ts).map(|s| s.persona));
        let persona = persona.map(|p| self.personas[p].as_str());
        Some((self.pages[page].url.as_str(), persona))
    }

    /// The addresses of the pages kept for `site`.
    pub fn site_urls(&self, site: &str) -> Vec<&str> {
        let pages = self.pages.iter();
        let kept = pages.filter(|p| self.by_url.contains_key(&p.url));
        let of_site = kept.filter(|p| self.destinations[p.destination].site == site);
        of_site.map(|p| p.url.as_str()).collect()
    }

    /// The destinations of `site` leave the history for good: their habit, pages and visits, and
    /// the visits in progress there. Visited again, a page starts afresh.
    pub fn forget_site(&mut self, site: &str) {
        let gone: Vec<usize> = (self.destinations.iter().enumerate())
            .filter(|(_, d)| d.site == site)
            .map(|(index, _)| index)
            .collect();
        self.forget_all(&gone);
    }

    /// Destination `index` leaves the history for good, as a forgotten site's do (the address
    /// bar's Shift+Delete).
    pub fn forget(&mut self, index: usize) {
        if index < self.destinations.len() {
            self.forget_all(&[index]);
        }
    }

    /// The sites the user asked never to be suggested, sorted.
    pub fn never_suggested(&self) -> Vec<&str> {
        let mut sites: Vec<&str> = self.never.iter().map(String::as_str).collect();
        sites.sort_unstable();
        sites
    }

    /// `site` is never suggested again, or is again. Its history is kept either way.
    pub fn never_suggest(&mut self, site: &str, never: bool) {
        if never {
            self.never.insert(site.to_owned());
        } else {
            self.never.remove(site);
        }
    }

    fn forget_all(&mut self, gone: &[usize]) {
        for &index in gone {
            let destination = &mut self.destinations[index];
            destination.habit = 0.0;
            destination.visits = 0;
            destination.by_persona.clear();
            self.writes.push(HistoryWrite::Forget(destination.id));
        }
        // What the address bar learned about them goes too, as in the store (ON DELETE CASCADE).
        self.picks.retain(|pick| !gone.contains(&pick.destination));
        self.demotes.retain(|(_, d), _| !gone.contains(d));
        // Their visits' parts are gone with the habit: a later expiry takes nothing out again.
        self.spent
            .retain(|spent| !gone.contains(&spent.destination));
        let pages = &self.pages;
        self.by_url
            .retain(|_, page| !gone.contains(&pages[*page].destination));
        self.open
            .retain(|_, open| !gone.contains(&pages[open.page].destination));
    }

    /// Visits that began before `before` leave the history for good: out of their destinations'
    /// habits now, and deleted from the store with the pages and destinations they leave empty.
    pub fn expire(&mut self, before: i64, now: i64) {
        let mut touched = Vec::new();
        let destinations = &mut self.destinations;
        self.spent.retain(|spent| {
            if spent.ts >= before {
                return true;
            }
            let destination = &mut destinations[spent.destination];
            let left = destination.habit * decay(now - destination.habit_ts)
                - spent.base * decay(now - spent.ts);
            destination.visits = destination.visits.saturating_sub(1);
            destination.count(spent.persona, false);
            destination.habit = if destination.visits == 0 {
                0.0
            } else {
                left.max(0.0)
            };
            destination.habit_ts = now;
            touched.push(spent.destination);
            false
        });
        touched.sort_unstable();
        touched.dedup();
        // What the address bar learned about a destination left empty goes with it, as in the
        // store (ON DELETE CASCADE).
        let gone: HashSet<usize> = (touched.iter().copied())
            .filter(|&d| self.destinations[d].visits == 0)
            .collect();
        self.picks.retain(|pick| !gone.contains(&pick.destination));
        self.demotes.retain(|(_, d), _| !gone.contains(d));
        let rows = touched
            .into_iter()
            .map(|d| HistoryWrite::Destination(self.destinations[d].row()));
        self.writes.extend(rows);
        self.writes.push(HistoryWrite::Expire(before));
        // Pages with no visit left go, as the store deletes them; a tab's page stays.
        let open: HashSet<usize> = self.open.values().map(|open| open.page).collect();
        let last = &self.last;
        self.by_url
            .retain(|_, page| last[*page] >= before || open.contains(page));
    }

    /// Page `url`, if the history still keeps it (not forgotten, not expired) and its site is
    /// not one the user asked never to be suggested: what search by meaning may show (D82).
    pub fn recallable(&self, url: &str) -> Option<&Page> {
        let page = &self.pages[*self.by_url.get(url)?];
        let site = &self.destinations[page.destination].site;
        (!self.never.contains(site)).then_some(page)
    }

    /// What to write to the store since the last call, in order.
    pub fn take_writes(&mut self) -> Vec<HistoryWrite> {
        std::mem::take(&mut self.writes)
    }

    fn destination(&mut self, prefix: String, name: String, site: String) -> usize {
        if let Some(&index) = self.by_prefix.get(&prefix) {
            return index;
        }
        let index = self.destinations.len();
        self.by_prefix.insert(prefix.clone(), index);
        self.texts.push(rank::text(&name, &prefix));
        self.latest.push(usize::MAX);
        self.destinations.push(Destination {
            id: self.destinations.last().map_or(1, |d| d.id + 1),
            prefix,
            name,
            site,
            habit: 0.0,
            habit_ts: 0,
            visits: 0,
            by_persona: Vec::new(),
        });
        index
    }

    /// The index of persona `id` in `personas`, added the first time.
    fn persona(&mut self, id: &str) -> usize {
        match self.personas.iter().position(|p| p == id) {
            Some(index) => index,
            None => {
                self.personas.push(id.to_owned());
                self.personas.len() - 1
            }
        }
    }

    /// The personas destination `index` is a habit in (two counted visits or more there), most
    /// visited first.
    pub fn habitual_in(&self, index: usize) -> Vec<&str> {
        let mut counts = self.destinations[index].by_persona.clone();
        counts.retain(|(_, n)| *n >= 2);
        counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        counts
            .iter()
            .map(|(p, _)| self.personas[*p].as_str())
            .collect()
    }

    fn page(&mut self, url: &str, destination: usize) -> usize {
        if let Some(&index) = self.by_url.get(url) {
            return index;
        }
        let index = self.pages.len();
        self.by_url.insert(url.to_owned(), index);
        self.last.push(0);
        rank::add_page(&mut self.texts[destination], url, "");
        self.pages.push(Page {
            id: self.pages.last().map_or(1, |p| p.id + 1),
            url: url.to_owned(),
            title: String::new(),
            destination,
        });
        index
    }

    /// A visit is over: its part goes into its destination's habit, and it is written.
    fn end(&mut self, open: Open, now: i64, hop: bool) {
        let shown_ms = open.shown_ms + open.shown_since.map_or(0, |since| (now - since).max(0));
        let kind = match () {
            _ if hop => Kind::Hop,
            _ if !open.ever_shown => Kind::Background,
            _ => open.kind,
        };
        let page = &self.pages[open.page];
        let destination = &mut self.destinations[page.destination];
        if kind.weight() > 0.0 {
            destination.habit = destination.habit * decay(now - destination.habit_ts)
                + contribution(kind, shown_ms, open.ts, now);
            destination.habit_ts = now;
            destination.visits += 1;
            destination.count(open.persona, true);
            self.spent.push(Spent {
                ts: open.ts,
                destination: page.destination,
                persona: open.persona,
                base: kind.weight() * dwell(shown_ms),
            });
        }
        self.writes.extend([
            HistoryWrite::Destination(destination.row()),
            HistoryWrite::Url(UrlRow {
                id: page.id,
                url: page.url.clone(),
                title: page.title.clone(),
                destination: destination.id,
            }),
            HistoryWrite::Visit(VisitRow {
                url: page.id,
                ts: open.ts,
                kind: kind.name().to_owned(),
                dwell_ms: shown_ms,
                persona: self.personas[open.persona].clone(),
            }),
        ]);
    }
}

#[cfg(test)]
mod tests;
