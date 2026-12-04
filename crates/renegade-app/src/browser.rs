//! The browser window as the app sees it: the shell, the tabs, which tab shows, the keyboard
//! shortcuts, and the shell's RPC (`renegade://shell/rpc/<command>`, ARCHITECTURE §9).

mod favicons;
mod home;
mod mouse;
pub use home::SHIELD_BLOCKED;
mod nudge;
mod panel;
mod site_card;
mod spaces;
mod tab_groups;
mod tab_tree;
mod translate;
mod upkeep;
mod windows;

use tab_tree::{Step, To};
use windows::Win;

use crate::{
    address::{self, SearchEngines},
    forge::{self, Forge},
    gestures::Gestures,
    import, keys, logfile,
    logins::{self, Logins, Picked},
    omnibox::{self, Omnibox, Row},
    packs::{self, Packs},
    pages,
    recipes::Recipes,
    report, scrub,
    shield::ShieldLists,
    storage, triage,
};
use renegade_engine::{
    Answer, Download, DownloadAction, Engine, EngineDelegate, EngineEvent, Filtered, Frame, Key,
    Nav, PageCommand, PageRequest, PageResponse, Rect, Request, ResourceKind, Verdict, ViewId,
    ViewOptions, WindowBounds, WindowButton,
};
use renegade_nav::{History, Item, Kind, List};
use renegade_personas::{AccountHints, Character, IdentityPack, Persona};
use renegade_recipes::Origin;
use renegade_shield::verifier::{Fix, Health};
use renegade_shield::{
    Shield,
    agent::{self, Consent, Heard, Hidden},
    sponsorblock::{self, Lookups},
};
use renegade_store::{
    Bookmark, ClosedWindow, NamedSession, PersonaSite, PersonaTruth, SavedTab, Session, Setting,
    ShelfItem, ShelfWrite, Space, TabGroup, Writer,
};
use renegade_vault::agent::Heard as VaultHeard;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

/// The search engine chosen on the welcome or settings page: a pack engine id.
pub const SEARCH_ENGINE: Setting<String> = Setting::new("search.engine");
/// The welcome page has been shown (it is shown once).
pub const WELCOME_SHOWN: Setting<bool> = Setting::new("welcome.shown");
/// Chromium's Secure DNS (ARCHITECTURE §12): on unless turned off in Settings.
pub const SECURE_DNS: Setting<bool> = Setting::new("network.secure_dns");
/// What Forge and Rebuild say on a page whose content is restricted (D179).
const RESTRICTED_STATUS: &str = "This page is for subscribers or signed-in users. Renegade doesn't rebuild it or write fixes for it.";
/// Whether the history records visits: on unless turned off in Settings.
pub const HISTORY_ON: Setting<bool> = Setting::new("history.on");
/// How long the history keeps a visit: a number of days from [`HISTORY_PERIODS`], or `forever`.
pub const HISTORY_DAYS: Setting<String> = Setting::new("history.days");
/// The periods Settings offers, in days, and the default (the owner's choice, 2026-11-24).
const HISTORY_PERIODS: [u32; 4] = [7, 30, 90, 365];
pub const HISTORY_DEFAULT_DAYS: u32 = 90;

/// How long `text` (an [`HISTORY_DAYS`] value) keeps a visit: `Some(None)` for ever, `None` if
/// it is no period Settings offers.
pub fn history_days(text: &str) -> Option<Option<u32>> {
    match text {
        "forever" => Some(None),
        days => days
            .parse()
            .ok()
            .filter(|d| HISTORY_PERIODS.contains(d))
            .map(Some),
    }
}
/// The sites never suggested in the address bar, one a line (the list's "Never suggest this
/// site", undone in Settings › History).
pub const NEVER_SUGGEST: Setting<String> = Setting::new("history.never_suggest");
/// Scrub's rules per site and the presets the user saved, as JSON (`scrub::Rules`).
pub const SCRUB_RULES: Setting<String> = Setting::new("scrub.rules");
/// After how many days not viewed a tab is stale, dimmed in the sidebar (Settings › Tabs), and
/// after how many it goes to the shelf by itself, or `off`.
pub const TABS_STALE_DAYS: Setting<String> = Setting::new("tabs.stale_days");
pub const TABS_SHELVE_DAYS: Setting<String> = Setting::new("tabs.shelve_days");
/// The defaults (docs/specs/tabs-and-omnibox.md, Tabs age) and what Settings offers.
pub const STALE_DAYS: u32 = 3;
pub const SHELVE_DAYS: u32 = 7;
const STALE_CHOICES: [u32; 4] = [1, 3, 7, 14];
const SHELVE_CHOICES: [u32; 4] = [3, 7, 14, 30];

/// The days in `text` if Settings offers them for stale tabs.
pub fn stale_days(text: &str) -> Option<u32> {
    text.parse().ok().filter(|d| STALE_CHOICES.contains(d))
}

/// The days in `text` if Settings offers them for shelving, `Some(None)` for `off`.
pub fn shelve_days(text: &str) -> Option<Option<u32>> {
    match text {
        "off" => Some(None),
        days => days
            .parse()
            .ok()
            .filter(|d| SHELVE_CHOICES.contains(d))
            .map(Some),
    }
}

/// Tabs along the top, a horizontal strip, instead of down the side (Settings › Tabs): the
/// default for new windows; each window keeps its own (D165).
pub const TABS_STRIP: Setting<bool> = Setting::new("tabs.strip");
/// The narrowest and widest the sidebar is dragged to, in DIP (D165). ui/shell.js has the same.
const SIDEBAR_WIDTH: (i16, i16) = (180, 480);
/// The sidebar (or the tab strip) hidden, Ctrl+Shift+B.
pub const SIDEBAR_HIDDEN: Setting<bool> = Setting::new("shell.sidebar_hidden");
/// The theme, Settings › General: `dark`, `light` or `system` ([`pages::Theme`], D114).
pub const THEME: Setting<String> = Setting::new("shell.theme");
/// The shortcuts rebound in Settings (`keys::Bindings`, JSON).
pub const SHORTCUTS: Setting<String> = Setting::new("shell.shortcuts");
/// Mouse gestures, Settings › Gestures (`gestures::Gestures`, JSON; D174).
pub const GESTURES: Setting<String> = Setting::new("shell.gestures");
/// Search suggestions in the address bar (Settings › Search engine): off unless turned on.
pub const SEARCH_SUGGESTIONS: Setting<bool> = Setting::new("search.suggestions");
/// SponsorBlock in Settings › Shield: `skip`, `mark` or `off` (see [`sponsorblock::Mode`]).
pub const SPONSORBLOCK: Setting<String> = Setting::new("shield.sponsorblock");

/// What the vault's suggested passwords are made of (Settings › Vault), as
/// `renegade_vault::generator::Recipe::to_text` writes it.
pub const VAULT_GENERATOR: Setting<String> = Setting::new("vault.generator");
/// The vault's breach check in Settings › Vault (ARCHITECTURE §12): off unless turned on.
pub const VAULT_BREACH_CHECK: Setting<bool> = Setting::new("vault.breachCheck");

/// The sites whose background tabs keep running (D42), separated by spaces.
pub const KEEP_RUNNING: Setting<String> = Setting::new("tabs.keep_running");

/// What the app starts with, read from the store before the engine runs.
#[derive(Default)]
pub struct Start {
    /// The windows and their tabs saved last time, a [`Session`] a window.
    pub session: Vec<Session>,
    /// URLs from the command line, opened after the saved tabs.
    pub urls: Vec<String>,
    /// The saved search engine choice.
    pub search_engine: Option<String>,
    pub show_welcome: bool,
    pub secure_dns: bool,
    pub keep_running: Vec<String>,
    /// The address bar asks the search engine for suggestions as you type.
    pub suggestions: bool,
    /// The tabs are a horizontal strip.
    pub strip: bool,
    pub sidebar_hidden: bool,
    /// Shield's counts kept (`home::SHIELD_BLOCKED`'s text).
    pub shield_blocked: String,
    pub theme: pages::Theme,
    pub shortcuts: keys::Bindings,
    /// The `shell.gestures` setting as kept (D174).
    pub gestures: String,
    /// Days not viewed before a tab is stale (`None`: the default), and before it is shelved
    /// (`None`: never).
    pub stale_days: Option<u32>,
    pub shelve_days: Option<u32>,
    /// The history records nothing (Settings › History).
    pub history_off: bool,
    /// How many days the history keeps a visit; `None`, for ever.
    pub history_days: Option<u32>,
    /// Where page reports go: `<profile>/reports`.
    pub reports: PathBuf,
    /// The user stylesheet, `<profile>/user.css` (D118).
    pub user_css: PathBuf,
    /// `--safe-mode`: this start ignores the user stylesheet.
    pub safe_mode: bool,
    /// The site recipes kept, already given to Shield.
    pub recipes: Recipes,
    /// The user's choice for SponsorBlock (its pack comes with `shield-core`).
    pub sponsor_mode: sponsorblock::Mode,
    /// The packs channel (none in tests that need no packs).
    pub packs: Option<Packs>,
    /// The free-alternative nudges (D152), from the `nudges` pack.
    pub nudges: crate::nudges::Nudges,
    /// The page translator's settings and languages (D177).
    pub translate: crate::translate::Translate,
    /// The history kept (renegade-nav).
    pub history: History,
    /// The personas, in the order they were made: at least one, the first.
    pub personas: Vec<Persona>,
    /// The `identity` pack, which new personas draw their characters from.
    pub identity: Option<IdentityPack>,
    /// Where sites' pages name the signed-in account (the `identity` pack's `accounts.json`).
    pub account_hints: AccountHints,
    /// The accounts the personas were last seen signed in as.
    pub persona_sites: Vec<PersonaSite>,
    /// The sites the personas tell the truth (truth mode).
    pub persona_truths: Vec<PersonaTruth>,
    /// Bounce tracking's records (`bounce`).
    pub bounces: Vec<renegade_store::Bounce>,
    /// The shelf: tabs closed by the user, oldest first.
    pub shelf: Vec<ShelfItem>,
    /// The recently closed windows, newest first (D167).
    pub closed_windows: Vec<ClosedWindow>,
    /// The downloads list, pruned, newest first (D172).
    pub downloads: Vec<renegade_store::DownloadRow>,
    /// The sessions the user saved, oldest first.
    pub sessions: Vec<NamedSession>,
    /// The spaces, in their order (D171).
    pub spaces: Vec<Space>,
    /// The bookmarks, oldest first.
    pub bookmarks: Vec<Bookmark>,
    /// The site icons kept: (host, PNG).
    pub favicons: Vec<(String, Vec<u8>)>,
    /// Scrub's rules per site and saved presets.
    pub scrub_rules: scrub::Rules,
    /// The vault's login offers (M5).
    pub logins: Logins,
    /// The AI's setup (M6).
    pub ai: crate::ai::Ai,
    /// The installed extensions (M9).
    pub extensions: crate::extensions::Extensions,
    /// Renegade's own updates (M8, D132).
    pub updates: crate::updates::Updates,
}

pub struct Browser<E> {
    state: Mutex<State<E>>,
    /// Outside the lock: the engine's IO thread asks it about every request.
    shield: Arc<Shield>,
}

struct State<E> {
    engine: E,
    engines: SearchEngines,
    /// The chosen search engine's id; an engine the pack no longer has means its default.
    search_engine: String,
    store: Writer,
    start: Option<Start>,
    shell: Option<ViewId>,
    /// The shell's page has asked for the state (`ready`); events reach it from then on.
    shell_ready: bool,
    /// The last state sent to the shell. Sending the same again would make it redraw for
    /// nothing, possibly under the mouse in the middle of a click.
    pushed: String,
    tabs: Vec<Tab>,
    active: usize,
    /// Where tab content goes, as the shell reports it (`layout`).
    content: Rect,
    /// The window's last normal bounds, and whether it is maximized.
    window: Option<WindowBounds>,
    /// The session last handed to the store.
    saved: Option<Vec<Session>>,
    /// The other windows' own parts, while this one is handled (`windows`, D141).
    others: Vec<Win>,
    /// The window the user is in, by its shell: where what comes from no window goes (a tab an
    /// extension opened), and the one handled between events.
    home: Option<ViewId>,
    /// The window is closing and its tabs with it: those closes are not saved, so the tabs
    /// come back next time.
    closing: bool,
    /// This window, not the last, is closing: as it was when it began to (D167). Its tabs close
    /// into it, not to the shelf, and it is kept once the window has closed.
    closing_window: Option<Session>,
    /// The space this window shows (D171).
    space: Option<i64>,
    /// The spaces, in their order, and those no window shows with their tabs (D171).
    spaces: Vec<Space>,
    parked: Vec<Session>,
    /// The downloads list: the store's, with this run's progress (D172).
    downloads: crate::downloads::Downloads,
    secure_dns: bool,
    /// The sites never frozen in the background, sorted.
    keep_running: Vec<String>,
    suggestions: bool,
    /// Tabs along the top in a new window (Settings › Tabs, "Default for new windows").
    strip_default: bool,
    /// This window's tabs are along the top (D165).
    strip: bool,
    /// This window's sidebar width in DIP, dragged by its edge; `None`: the shell's default.
    sidebar_width: Option<i32>,
    sidebar_hidden: bool,
    theme: pages::Theme,
    user_css: PathBuf,
    safe_mode: bool,
    shortcuts: keys::Bindings,
    /// Settings › Shortcuts waits for the key of this command, pressed on the settings page.
    recording: Option<&'static str>,
    gestures: Gestures,
    /// Settings › Gestures waits for a stroke drawn on the settings page, for this action.
    recording_gesture: Option<String>,
    stale_days: u32,
    shelve_days: Option<u32>,
    /// Full screen the user asked for (F11).
    window_fullscreen: bool,
    /// The tab whose page is in full screen (a video's button).
    page_fullscreen: Option<ViewId>,
    lists: ShieldLists,
    recipes: Recipes,
    packs: Option<Packs>,
    reports: PathBuf,
    /// Reports waiting for their page's HTML: page source id → the report's folder.
    reporting: HashMap<u64, PathBuf>,
    /// Shield's automatic recipes waiting for their trial (recipes.md), by site.
    trials: HashMap<String, Trial>,
    /// Pages started so far, in every tab: a trial is judged only on a page that started after
    /// its recipe was made.
    page_starts: u64,
    /// The tracking pixels' rules added this run, so that one pixel is learned once.
    learned: HashSet<String>,
    /// SponsorBlock: the user's choice, and the answers and lookups of this run.
    sponsor_mode: sponsorblock::Mode,
    lookups: Lookups,
    /// The visits, destinations and their habit (docs/specs/tabs-and-omnibox.md).
    history: History,
    history_off: bool,
    history_days: Option<u32>,
    /// When visits past `history_days` were last deleted.
    expired_at: i64,
    /// When old tabs were last shelved.
    aged_at: i64,
    /// The address bar's list.
    omnibox: Omnibox,
    /// The popups under the top bar's buttons (D146).
    panel: panel::Panel,
    personas: Vec<Persona>,
    identity: Option<IdentityPack>,
    account_hints: AccountHints,
    /// The account each persona is signed in as on a site, by (persona, site).
    accounts: HashMap<(String, String), String>,
    /// Truth mode's scope on a site, by (persona, site) (`identity`).
    truth: HashMap<(String, String), String>,
    /// Bounce tracking's records, by (persona, site).
    bounces: HashMap<(String, String), renegade_store::Bounce>,
    /// Pages read for their account (page source id → persona and site).
    account_reads: HashMap<u64, (String, String)>,
    /// Personas made by "Sign in with another account": named after the account once seen.
    name_after_account: HashSet<String>,
    /// The (persona, site) accounts the vault named this run, which page hints leave alone.
    vault_named: HashSet<(String, String)>,
    /// The shelf, oldest first (docs/specs/tabs-and-omnibox.md, Closing is never losing).
    shelf: Vec<Shelved>,
    /// The recently closed windows, newest first (D167).
    closed_windows: Vec<ClosedWindow>,
    /// Split view: the tabs side by side, left and right (docs/specs/tabs-and-omnibox.md,
    /// Fewer tabs in the first place). The showing tab is one of them.
    split: Option<(ViewId, ViewId)>,
    /// The page peeked at, if any.
    peek: Option<Box<Peek>>,
    /// The sessions the user saved, oldest first (docs/specs/tabs-and-omnibox.md, Sessions).
    sessions: Vec<NamedSession>,
    /// What Shield blocked, for the new tab page, and its text as last written.
    blocked: home::Blocked,
    blocked_saved: String,
    bookmarks: Vec<Bookmark>,
    favicons: favicons::Favicons,
    scrub_rules: scrub::Rules,
    /// Tabs running with the cache disabled: their site is never cached.
    cache_off: HashSet<ViewId>,
    /// Scrubs on close waiting for a tab of their persona to go through: (persona, site,
    /// origins, what). ponytail: in memory; lost if Renegade closes first.
    waiting_scrubs: Vec<(String, String, Vec<String>, scrub::What)>,
    /// Tabs closing into a session: not shelved.
    saving: HashSet<ViewId>,
    /// The triage sheet was asked for (it also shows from `triage::THRESHOLD` tabs).
    triage_asked: bool,
    /// The proposals shown when the sheet was put away (their keys): it does not come back by
    /// itself until it has another one to show (D159). ponytail: for this run only.
    triage_dismissed: HashSet<String>,
    /// The proposal applied last, and how to take it back.
    triage_undo: Option<(String, Undo)>,
    /// The manual tab groups (D136), and the last id given to one.
    groups: Vec<tab_groups::Group>,
    next_group: u64,
    /// The duplicate the shell offers to switch to, if any.
    duplicate: Option<Duplicate>,
    /// DevTools answers awaited, by id: Scrub's clears and size readings.
    asked: HashMap<u64, Asked>,
    /// Scrubs under way: the clears each tab still waits for before it loads again.
    scrubbing: HashMap<ViewId, usize>,
    /// The storage manager's last reading (Settings › Sites).
    storage: storage::Scan,
    /// The Scrub panel's size reading: bytes so far and answers still to come.
    sizing: (u64, usize),
    logins: Logins,
    ai: crate::ai::Ai,
    extensions: crate::extensions::Extensions,
    updates: crate::updates::Updates,
    /// Forge's run, the one under way or the last (D84).
    forge: Option<Forge>,
    /// The hints at moments the AI would have helped and is off (D106).
    hints: crate::hints::Hints,
    /// The free-alternative nudges (D152), and the card asked last: its tab and what it says.
    nudges: crate::nudges::Nudges,
    card: Option<(ViewId, crate::nudges::Card)>,
    /// The page translator (D177): its settings, each tab's page that was offered or
    /// translated, and the language each tab translated last, translated again on its next
    /// page in that language.
    translate: crate::translate::Translate,
    translations: HashMap<ViewId, translate::Page>,
    translating: HashMap<ViewId, String>,
    /// Sites Upkeep re-asked the AI about without a click in this run: once each (D105).
    reasked: HashSet<String>,
    /// Reforge's rebuilt pages, in memory only: the tab, the page's address token and the page
    /// (D96). The last [`REBUILT_KEPT`] a tab, so Back finds them; gone with the tab.
    reforged: Vec<(ViewId, String, String)>,
    /// Tabs that followed a link out of a rebuilt page to one the site's extractor takes: the
    /// page is rebuilt once loaded (D97).
    following: HashSet<ViewId>,
    /// Upkeep's check under way, in its hidden view (D148).
    check: Option<upkeep::Check>,
    /// Whether the user is away, for Upkeep's schedule (a stand-in in tests).
    away: fn() -> bool,
}

/// Rebuilt pages kept a tab.
const REBUILT_KEPT: usize = 10;

/// A peek: a page over the showing tab, opened by Shift+click (Fewer tabs in the first place).
/// Its tab is ready to become a real one; until then it is in no list, history or session.
struct Peek {
    tab: Tab,
    opener: ViewId,
}

/// A link asked to open in a new tab at an address a tab of the same persona already shows: what
/// it asked, kept until the user picks that tab or opens another.
struct Duplicate {
    opener: ViewId,
    url: String,
    persona: String,
    background: bool,
    existing: ViewId,
}

/// A tab on the shelf, and the tab it was opened from, while that one is open in this run.
struct Shelved {
    item: ShelfItem,
    parent: Option<ViewId>,
    /// The view it was, in this run: what triage's undo looks for.
    view: Option<ViewId>,
}

/// How to take back the triage proposal applied last.
enum Undo {
    /// Tabs closed: (address, title, persona, parent), to open again.
    Reopen(Vec<(String, String, String, Option<ViewId>)>),
    /// Tabs shelved: put them back.
    Unshelve(Vec<ViewId>),
    /// Tabs made a group: the order, parents and groups before.
    Regroup {
        order: Vec<ViewId>,
        parents: Vec<(ViewId, Option<ViewId>)>,
        in_groups: Vec<(ViewId, Option<u64>)>,
        groups: Vec<tab_groups::Group>,
    },
    /// A trail saved and closed: reopened, and the session deleted.
    Unsave(i64),
}

/// What a DevTools command was sent for.
enum Asked {
    /// A scrub of this tab's site: it loads again once the last one is answered.
    Clear(ViewId),
    /// The persona's cookies, of which the site's are deleted next, in that scrub.
    Cookies(ViewId, String),
    /// The storage one origin of the site uses, for the Scrub panel.
    Usage,
    /// The persona's cookies, of which a bounce tracker's are deleted next.
    BounceCookies(ViewId, String),
    /// A bounce tracker's data cleared: nothing follows.
    Bounced,
    /// The storage one origin of a site uses in a persona, for the storage manager.
    StorageUsage(String, String),
    /// A persona's cookies, for the storage manager: (persona, the tab asked through).
    StorageCookies(String, ViewId),
    /// The link an up stroke began on in this tab, if any (D174).
    GestureLink(ViewId),
}

/// An automatic recipe on trial: judged by the verifier on the site's next page.
struct Trial {
    id: String,
    /// The page's visible text when the recipe was made.
    text: u32,
    /// The page start count then.
    after: u64,
}

/// The most the verifier reloads one page by itself (the loop guard).
const VERIFIER_RELOADS: u8 = 2;

struct Tab {
    view: ViewId,
    title: String,
    url: String,
    /// Its persona's id: the jar its cookies and storage are in.
    persona: String,
    /// The tab that takes its place once its view has closed: the same address in another
    /// persona's jar, already loading, hidden (`State::move_tab`).
    moving_to: Option<Box<Tab>>,
    /// The tab it was opened from (its trail's root has none). A child comes after its parent in
    /// `State::tabs`, which is the sidebar's order.
    parent: Option<ViewId>,
    /// Pinned tabs lead the list, in a row of their own, and belong to no trail.
    pinned: bool,
    /// The name the user gave the trail this tab starts.
    trail: Option<String>,
    /// The manual group it is in (`State::groups`, D136).
    group: Option<u64>,
    /// Its sound muted by the user (D164), for the tab's life; not saved with the session.
    muted: bool,
    loading: bool,
    can_go_back: bool,
    can_go_forward: bool,
    /// Its zoom in percent; the engine remembers it per site.
    zoom: u32,
    /// The page's requests, in order, with what Shield did with each: the first `LOG_MAX`.
    /// The blocked ones are the page ledger (rule 7); a report keeps them all.
    requests: Vec<(Request, Verdict)>,
    /// Requests past `LOG_MAX`, not kept.
    not_kept: u32,
    /// How many requests Shield blocked on this page.
    blocked: u32,
    /// What layer 2 hid on this page, by frame id, as each frame's agent last said: the rest
    /// of the ledger.
    hidden: HashMap<String, Hidden>,
    /// What Cookie Monster did with the page's cookie banners, by frame id.
    consent: HashMap<String, Consent>,
    /// The page's visible text in characters, as the verifier last measured it.
    text: u32,
    /// The number of its page start (see `State::page_starts`).
    started: u64,
    /// The verifier's own reloads of the page at this address: the loop guard.
    reloads: (String, u8),
    /// The address the tab's last document was asked for, and where Shield sent it instead,
    /// if it did: for the verifier's error probe. Kept past the page's start, which may come
    /// after its request was reported.
    document: Option<(String, String)>,
    /// The verifier's ledger lines for the next page the tab starts: the page it loads as
    /// asked. (That page may start before the tab's address changes.)
    carried: Vec<String>,
    /// How the tab's next address came about, if the app sent it there (the history's kind).
    next_kind: Option<Kind>,
    /// The page's question for the user's location, waiting for an answer: its id and the
    /// origin that asks.
    asked: Option<(u64, String)>,
    /// Its way through sites, for bounce tracking.
    chain: crate::bounce::Chain,
    /// When it was last viewed (milliseconds since 1970): now while it shows.
    viewed: i64,
    /// Resumed from a session and not shown yet: its view is blank, and loads `url` when first
    /// shown.
    lazy: bool,
    /// Where its page is scrolled, as the page's agent last said (D147): kept with it on the
    /// shelf and in sessions.
    scroll: (i32, i32),
    /// Restored: where its page at this address goes back to, once, when it has loaded.
    scroll_back: Option<(String, (i32, i32))>,
}

impl Tab {
    /// Elements layer 2 hid or changed on the page, in all its frames.
    fn hidden_elements(&self) -> u32 {
        self.hidden
            .values()
            .fold(0, |sum, h| sum.saturating_add(h.elements))
    }

    /// The page's cookie banners and what Cookie Monster did with each, as
    /// `{ cmp, outcome }`, in no order.
    fn consents(&self) -> Vec<Value> {
        let all = self.consent.values();
        let all = all.map(|c| json!({ "cmp": c.cmp, "outcome": c.outcome.name() }));
        all.collect()
    }

    /// Hidden ad frames layer 2 stopped on the page.
    fn stopped_frames(&self) -> u32 {
        self.hidden
            .values()
            .fold(0, |sum, h| sum.saturating_add(h.frames))
    }

    /// The rules that hid them, with how many each hid, most first.
    fn hidden_rules(&self) -> Vec<(String, u32)> {
        let mut rules: HashMap<&str, u32> = HashMap::new();
        for (rule, n) in self.hidden.values().flat_map(|h| &h.rules) {
            let sum = rules.entry(rule).or_default();
            *sum = sum.saturating_add(*n);
        }
        let mut rules: Vec<(String, u32)> =
            rules.into_iter().map(|(r, n)| (r.to_owned(), n)).collect();
        rules.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        rules
    }
}

/// Where a tab's ledger keeps layer 3's attributions.
const LAYER3_LEDGER: &str = "layer 3";

/// Where it keeps what the verifier did.
const VERIFIER_LEDGER: &str = "verifier";

/// Where it keeps the tracking pixels the 1×1 image heuristic found.
const PIXEL_LEDGER: &str = "tracking pixels";

/// Where it keeps the video segments SponsorBlock skipped.
const SPONSOR_LEDGER: &str = "SponsorBlock";

/// A restored tab's page at `url`, scrolled to `scroll` when it was put away, goes back there
/// (D147): not to the top, which it starts at anyway, and not where the address names a place of
/// its own (a fragment), which the page scrolls to itself.
fn scroll_back(url: &str, scroll: (i32, i32)) -> Option<(String, (i32, i32))> {
    (scroll != (0, 0) && !url.contains('#')).then(|| (url.to_owned(), scroll))
}

/// A time in a video as players show it: `1:02`, `1:00:05`.
fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    match h {
        0 => format!("{m}:{s:02}"),
        h => format!("{h}:{m:02}:{s:02}"),
    }
}

/// Where a tab's ledger keeps what the body filter took out of the page's requests, beside the
/// frames' own entries.
const BODY_LEDGER: &str = "body filter";

/// Where it keeps what the body filter took out of the page's document at `url`.
fn document_ledger(url: &str) -> String {
    let url = url.split_once('#').map_or(url, |(page, _)| page);
    format!("document {url}")
}

const DAY_MS: i64 = 86_400_000;

/// How often visits past their period are looked for while Renegade runs (as pages start), on top
/// of the look at start.
const EXPIRE_EVERY_MS: i64 = 3_600_000;

/// Milliseconds since 1970, the history's clock.
fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// How many requests a page's log keeps; the counts go on.
const LOG_MAX: usize = 2000;

impl<E: Engine> Browser<E> {
    pub fn new(
        engine: E,
        engines: SearchEngines,
        store: Writer,
        mut start: Start,
        lists: ShieldLists,
    ) -> Self {
        let recipes = std::mem::take(&mut start.recipes);
        let packs = start.packs.take();
        let history = std::mem::take(&mut start.history);
        let search_engine = start
            .search_engine
            .clone()
            .unwrap_or_else(|| engines.default.clone());
        let secure_dns = start.secure_dns;
        let keep_running = std::mem::take(&mut start.keep_running);
        let suggestions = start.suggestions;
        let strip = start.strip;
        let sidebar_hidden = start.sidebar_hidden;
        let theme = start.theme;
        let (user_css, safe_mode) = (start.user_css.clone(), start.safe_mode);
        let shortcuts = std::mem::take(&mut start.shortcuts);
        let gestures = Gestures::from_text(&start.gestures, mouse::known);
        let stale_days = start.stale_days.unwrap_or(STALE_DAYS);
        let shelve_days = start.shelve_days;
        let (history_off, history_days) = (start.history_off, start.history_days);
        let reports = start.reports.clone();
        let sponsor_mode = start.sponsor_mode;
        lists.shield.set_sponsor_mode(sponsor_mode);
        let personas = std::mem::take(&mut start.personas);
        let identity = start.identity.take();
        let logins = std::mem::take(&mut start.logins);
        let ai = std::mem::take(&mut start.ai);
        let extensions = std::mem::take(&mut start.extensions);
        let updates = std::mem::take(&mut start.updates);
        let nudges = std::mem::take(&mut start.nudges);
        let translate = std::mem::take(&mut start.translate);
        let account_hints = std::mem::take(&mut start.account_hints);
        let accounts = std::mem::take(&mut start.persona_sites)
            .into_iter()
            .map(|row| ((row.persona, row.site), row.account))
            .collect();
        let bounces = std::mem::take(&mut start.bounces)
            .into_iter()
            .map(|row| ((row.persona.clone(), row.site.clone()), row))
            .collect();
        let truth = std::mem::take(&mut start.persona_truths)
            .into_iter()
            .map(|row| ((row.persona, row.site), row.scope))
            .collect();
        let mut sessions = std::mem::take(&mut start.sessions);
        // D161: an import run again saved the same window again; the later copies go.
        for id in repeated_imports(&sessions) {
            sessions.retain(|s| s.id != id);
            store.delete_named_session(id);
        }
        let blocked_saved = std::mem::take(&mut start.shield_blocked);
        let bookmarks = std::mem::take(&mut start.bookmarks);
        let favicons = favicons::Favicons::new(std::mem::take(&mut start.favicons));
        let scrub_rules = std::mem::take(&mut start.scrub_rules);
        let closed_windows = std::mem::take(&mut start.closed_windows);
        let downloads = crate::downloads::Downloads::new(std::mem::take(&mut start.downloads));
        let spaces = std::mem::take(&mut start.spaces);
        let shelf = std::mem::take(&mut start.shelf)
            .into_iter()
            .map(|item| Shelved {
                item,
                parent: None,
                view: None,
            })
            .collect();
        Self {
            shield: lists.shield.clone(),
            state: Mutex::new(State {
                engine,
                engines,
                search_engine,
                store,
                start: Some(start),
                shell: None,
                shell_ready: false,
                pushed: String::new(),
                tabs: Vec::new(),
                active: 0,
                content: Rect::default(),
                window: None,
                saved: None,
                others: Vec::new(),
                home: None,
                closing: false,
                closing_window: None,
                downloads,
                secure_dns,
                keep_running,
                suggestions,
                strip_default: strip,
                strip,
                sidebar_width: None,
                sidebar_hidden,
                theme,
                user_css,
                safe_mode,
                shortcuts,
                recording: None,
                gestures,
                recording_gesture: None,
                stale_days,
                shelve_days,
                window_fullscreen: false,
                page_fullscreen: None,
                lists,
                recipes,
                packs,
                reports,
                reporting: HashMap::new(),
                trials: HashMap::new(),
                page_starts: 0,
                learned: HashSet::new(),
                sponsor_mode,
                lookups: Lookups::default(),
                history,
                history_off,
                history_days,
                expired_at: 0,
                aged_at: 0,
                omnibox: Omnibox::default(),
                panel: panel::Panel::default(),
                personas,
                identity,
                asked: HashMap::new(),
                scrubbing: HashMap::new(),
                storage: storage::Scan::default(),
                sizing: (0, 0),
                account_hints,
                accounts,
                truth,
                bounces,
                account_reads: HashMap::new(),
                name_after_account: HashSet::new(),
                vault_named: HashSet::new(),
                shelf,
                closed_windows,
                sessions,
                space: None,
                spaces,
                parked: Vec::new(),
                blocked: home::Blocked::from_text(&blocked_saved),
                blocked_saved,
                bookmarks,
                favicons,
                scrub_rules,
                cache_off: HashSet::new(),
                waiting_scrubs: Vec::new(),
                saving: HashSet::new(),
                triage_asked: false,
                triage_dismissed: HashSet::new(),
                triage_undo: None,
                groups: Vec::new(),
                next_group: 0,
                duplicate: None,
                peek: None,
                split: None,
                logins,
                ai,
                extensions,
                updates,
                forge: None,
                hints: Default::default(),
                nudges,
                card: None,
                translate,
                translations: HashMap::new(),
                translating: HashMap::new(),
                reasked: HashSet::new(),
                reforged: Vec::new(),
                following: HashSet::new(),
                check: None,
                away: upkeep::away,
            }),
        }
    }

    /// Ends the visits still open and waits until everything is on disk. Call once the engine
    /// has stopped.
    pub fn flush(&self) {
        let mut state = self.lock();
        state.history.close_all(now());
        state.save_history();
        state.store.flush();
    }

    fn lock(&self) -> MutexGuard<'_, State<E>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Each callback is handled in the window it comes from (D141): a key or an event in that of its
/// view, a shell's request in that shell's.
impl<E: Engine + Send> EngineDelegate for Browser<E> {
    fn on_key(&self, view: ViewId, key: Key) -> bool {
        self.lock().visit(view);
        let handled = self.key(view, key);
        self.lock().go_home();
        handled
    }

    fn on_page_request(&self, request: PageRequest) -> PageResponse {
        if request.from_shell {
            self.lock().enter(request.window);
        }
        let response = self.page_request(request);
        self.lock().go_home();
        response
    }

    fn on_event(&self, event: EngineEvent) {
        self.event(event);
    }

    fn on_request(&self, request: &Request) -> Verdict {
        self.verdict(request)
    }

    fn on_response_body(&self, request: &Request, body: &[u8]) -> Option<Filtered> {
        self.response_body(request, body)
    }

    fn on_agent_message(&self, view: ViewId, frame: &Frame, message: &str) -> Option<String> {
        self.lock().visit(view);
        let answer = self.agent_message(view, frame, message);
        self.lock().go_home();
        answer
    }
}

/// The view an event is about: the window it is in handles it.
fn event_view(event: &EngineEvent) -> Option<ViewId> {
    use EngineEvent::*;
    Some(match event {
        PermissionAsked { view, .. }
        | PermissionGone { view, .. }
        | Browsing { view, .. }
        | FocusLeaving { view, .. }
        | ViewClosed { view, .. }
        | TitleChanged { view, .. }
        | FaviconChanged { view, .. }
        | AddressChanged { view, .. }
        | LoadingChanged { view, .. }
        | ZoomChanged { view, .. }
        | Gesture { view, .. }
        | FullscreenChanged { view, .. }
        | PageStarted { view }
        | Requests { view, .. }
        | BodyFiltered { view, .. }
        | Loaded { view, .. }
        | OpenRequested { opener: view, .. }
        | PeekRequested { opener: view, .. }
        | WindowChanged { window: view, .. }
        | WindowClosing(view)
        | WindowClosed(view)
        | FocusChanged(Some(view)) => *view,
        _ => return None,
    })
}

impl<E: Engine + Send> Browser<E> {
    fn key(&self, view: ViewId, key: Key) -> bool {
        log::trace!("key down in {view:?}");
        if self.lock().record_shortcut(view, key) {
            // The settings page hears the key too, and shows the list again.
            return false;
        }
        if key
            == (Key {
                code: VK_ESCAPE,
                ..Key::default()
            })
        {
            let mut state = self.lock();
            // Esc in a peek closes it.
            if state.peek.as_ref().is_some_and(|p| p.tab.view == view) {
                state.close_peek(false);
                state.changed();
                return true;
            }
            // Esc leaves the full screen F11 asked for, and still reaches the page.
            if state.window_fullscreen {
                state.leave_fullscreen();
                state.changed();
            }
            return false;
        }
        let promote = Key {
            code: VK_RETURN,
            ctrl: true,
            ..Key::default()
        };
        if key == promote {
            let mut state = self.lock();
            if state.peek.as_ref().is_some_and(|p| p.tab.view == view) {
                state.close_peek(true);
                state.changed();
                return true;
            }
        }
        let mut state = self.lock();
        let Some(command) = command_for(key, &state.shortcuts) else {
            return false;
        };
        // Someone is using the window: a window close a page cancelled is over.
        state.close_cancelled();
        state.run(command, view);
        state.changed();
        true
    }

    fn page_request(&self, request: PageRequest) -> PageResponse {
        let Some((host, path)) = pages::split(&request.url) else {
            return pages::status(404);
        };
        // The engine already refuses these; a second lock on the same door.
        if host == "shell" && !request.from_shell {
            return pages::status(403);
        }
        if path == "/theme.css" {
            return self.lock().theme.css();
        }
        // Only for Renegade's own pages; a web page cannot reach the scheme anyway (D118).
        if path == "/user.css" {
            if !request.from_shell && pages::split(&request.frame_url).is_none() {
                return pages::status(403);
            }
            let file = {
                let state = self.lock();
                (!state.safe_mode).then(|| state.user_css.clone())
            };
            return pages::user_css(file.as_deref());
        }
        if host == "reforge" && path != "/reforge.css" {
            return self.lock().reforged_page(&request.url);
        }
        // About › Licences (D179): the notices built in, and those a release carries.
        if host == "licences" {
            match path {
                "/" => return pages::licences(),
                "/chromium" | "/rust" => {
                    return pages::licence_file(path).unwrap_or_else(|| pages::status(404));
                }
                _ => {}
            }
        }
        // An extension's icon: for the shell's tray, and for Settings' cards (only from the
        // settings page itself, so no other page learns which extensions are installed).
        if let Some(id) = path
            .strip_prefix("/extension-icon/")
            .filter(|_| host == "shell" || (host == "settings" && from_own_page(&request, host)))
        {
            let icon = self.lock().extensions.icon(id);
            return icon.map_or_else(|| pages::status(404), |(mime, data)| pages::ok(mime, data));
        }
        // A site's icon, for the shell's tabs (D159).
        if let Some(host_name) = path.strip_prefix("/favicon/").filter(|_| host == "shell") {
            let state = self.lock();
            let png = state.favicons.png(host_name);
            return png.map_or_else(
                || pages::status(404),
                |png| pages::ok("image/png", png.to_vec()),
            );
        }
        // The on-device translator (D177): its worker, which runs WebAssembly, and the files it
        // reads: the pack's glue, and the engine and models downloaded (only those the pack
        // names, once they are here).
        if host == "shell" && path == "/translate-worker.js" {
            return pages::translate_worker();
        }
        if let Some(name) = path.strip_prefix("/translate/").filter(|_| host == "shell") {
            let state = self.lock();
            let Some((catalog, store)) = &state.translate.device else {
                return pages::status(404);
            };
            if name == "bergamot-translator.js" {
                return pages::ok("text/javascript", catalog.glue.clone().into_bytes());
            }
            let wasm = name.ends_with(".wasm");
            let mime = if wasm {
                "application/wasm"
            } else {
                "application/octet-stream"
            };
            return (store.read(catalog, name))
                .map_or_else(|| pages::status(404), |bytes| pages::ok(mime, bytes));
        }
        let Some(command) = path.strip_prefix("/rpc/") else {
            return pages::file(host, path).unwrap_or_else(|| pages::status(404));
        };
        let own = matches!(host, "settings" | "welcome" | "newtab" | "downloads");
        if own && !from_own_page(&request, host) {
            log::warn!("refused {}: not from that page", request.url);
            return pages::status(403);
        }
        if !own && host != "shell" {
            return pages::status(404);
        }
        if request.method != "POST" {
            return pages::status(405);
        }
        let body = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let mut state = self.lock();
        let reply = match host {
            "shell" => {
                // The shell's own reports (its size, whether it shows, its start) come while its
                // window closes too: they are no sign that the user is back (D163).
                if !matches!(command, "layout" | "shown" | "ready") {
                    state.close_cancelled();
                }
                state.rpc(command, &body)
            }
            "newtab" => state.home_rpc(command, &body),
            "downloads" => state.downloads_rpc(command, &body),
            _ => state.settings_rpc(command, &body),
        };
        state.changed();
        pages::ok("application/json", reply.to_string().into_bytes())
    }

    fn event(&self, event: EngineEvent) {
        let mut state = self.lock();
        if let Some(view) = event_view(&event) {
            state.visit(view);
        }
        match event {
            EngineEvent::Ready => state.start(),
            EngineEvent::OpenRequested {
                opener,
                url,
                background,
            } => {
                // A link opened from a tab is opened as that tab's persona (personas.md, Part 2).
                let persona = match state.tabs.iter().find(|t| t.view == opener) {
                    Some(tab) => tab.persona.clone(),
                    None => state.current_persona(),
                };
                // Already open in that persona: the shell offers that tab instead (Duplicates).
                match state.open_at(&url, &persona) {
                    Some(existing) => {
                        state.duplicate = Some(Duplicate {
                            opener,
                            url,
                            persona,
                            background,
                            existing,
                        });
                    }
                    None => state.open_from(opener, url, persona, background),
                }
            }
            EngineEvent::PeekRequested { opener, url } => state.open_peek(opener, url),
            // A tab an extension opened: at the end, shown, in the persona it came from.
            EngineEvent::ExtensionTab { persona, url } => {
                let persona = state.known_persona(&persona);
                let tab = state.make_tab(url, String::new(), persona);
                let end = state.tabs.len();
                state.insert_tab(end, tab);
                state.select(end);
            }
            // Links and files another program opened (D166): tabs as the first persona, at the
            // end of the window the user was in, the first shown; that window comes to the front.
            EngineEvent::Relaunched { args, cwd } => {
                let cwd = Path::new(&cwd);
                let urls = args.iter().filter_map(|arg| crate::outside_url(arg, cwd));
                let (first, persona) = (state.tabs.len(), state.first_persona());
                for url in urls {
                    let tab = state.make_tab(url, String::new(), persona.clone());
                    state.tabs.push(tab);
                }
                state.select(first);
                if let Some(shell) = state.shell {
                    state.engine.activate_window(shell);
                }
            }
            EngineEvent::FocusLeaving { view, .. } => state.run(Command::SwitchFocus, view),
            EngineEvent::ViewClosed { view, with_window } => {
                state.closing |= with_window;
                state.closed(view);
            }
            EngineEvent::WindowClosing(_) => state.window_closing(),
            EngineEvent::WindowClosed(window) => state.window_closed(window),
            EngineEvent::WindowChanged { bounds, .. } => {
                // The list stays where it was put: it goes, and comes back with the next key.
                state.hide_list();
                // Maximized, the window keeps the bounds it is restored to.
                state.window = Some(match (bounds.maximized, state.window) {
                    (true, Some(normal)) => WindowBounds {
                        maximized: true,
                        screen: bounds.screen,
                        ..normal
                    },
                    _ => bounds,
                });
            }
            EngineEvent::FaviconChanged { view, png } => state.favicon_changed(view, png),
            EngineEvent::TitleChanged { view, title } => {
                state.history.titled(view.0, &title);
                if let Some(tab) = state.tab_mut(view) {
                    tab.title = title;
                }
            }
            EngineEvent::AddressChanged { view, url } => {
                let shown = state.active_view() == Some(view);
                let off = state.history_off;
                // What a burner shows never reaches the history: it goes with the burner.
                let burner = state.in_burner(view);
                // Nor what Upkeep's hidden view loads (D148): the user did not visit it.
                let unseen = state.is_check(view);
                state.keep_muted(view);
                state.follow_out_of_rebuilt(view, &url, burner);
                if let Some(tab) = state.tab_mut(view).filter(|t| !t.lazy) {
                    if tab.url != url {
                        tab.scroll = (0, 0);
                    }
                    tab.url.clone_from(&url);
                    let kind = tab.next_kind.take().unwrap_or(Kind::Link);
                    let site = renegade_shield::site(&url);
                    let persona = tab.persona.clone();
                    let history = &mut state.history;
                    if !off && !burner && !unseen {
                        let site = site.as_deref();
                        history.navigated(view.0, &url, &persona, site, kind, shown, now());
                    }
                    state.never_cache(view);
                    if !unseen {
                        state.run_waiting_scrubs(&persona, view);
                    }
                }
                if shown {
                    state.nudge(view);
                }
            }
            EngineEvent::LoadingChanged {
                view,
                loading,
                can_go_back,
                can_go_forward,
            } => {
                if let Some(tab) = state.tab_mut(view) {
                    tab.loading = loading;
                    tab.can_go_back = can_go_back;
                    tab.can_go_forward = can_go_forward;
                }
                if !loading {
                    state.keep_muted(view);
                    state.read_account(view);
                    if state.following.remove(&view) {
                        state.rebuild_followed(view);
                    }
                    if state.active_view() == Some(view) {
                        state.refresh_badges();
                    }
                }
            }
            // The shell's page is never told it lost focus (Views keeps the shell focused while
            // a tab has the keyboard): tell it, or its address bar would keep a stale caret.
            EngineEvent::FocusChanged(focus) => {
                // The user is in this window now.
                if focus.is_some() {
                    state.home = state.shell;
                }
                if focus.is_none() || focus != state.shell {
                    state.hide_list();
                    state.dispatch(json!({ "type": "blur" }));
                }
                let in_split = |v: ViewId| state.split.is_some_and(|(l, r)| v == l || v == r);
                if let Some(view) = focus.filter(|&v| in_split(v) && Some(v) != state.active_view())
                    && let Some(index) = state.tabs.iter().position(|t| t.view == view)
                {
                    state.active = index;
                }
            }
            EngineEvent::ZoomChanged { view, percent } => {
                if let Some(tab) = state.tab_mut(view) {
                    tab.zoom = percent;
                }
            }
            EngineEvent::Gesture { view, gesture } => state.gesture(view, gesture),
            EngineEvent::FullscreenChanged { view, fullscreen } => {
                state.page_fullscreen_changed(view, fullscreen)
            }
            EngineEvent::Download(download) => state.download_changed(download),
            EngineEvent::PageStarted { view } => {
                if now() - state.expired_at >= EXPIRE_EVERY_MS {
                    state.expire_history();
                }
                // Tab ageing: at the first page start, then hourly.
                if now() - state.aged_at >= EXPIRE_EVERY_MS {
                    state.aged_at = now();
                    state.shelve_old_tabs();
                }
                state.page_starts += 1;
                state.save_blocked();
                state.logins.page_started(view);
                state.translations.remove(&view);
                state.check_started(view);
                let started = state.page_starts;
                if let Some(tab) = state.tab_mut(view) {
                    tab.started = started;
                    tab.text = 0;
                    tab.requests.clear();
                    tab.not_kept = 0;
                    tab.blocked = 0;
                    // What the body filter took out of this very document may have come first.
                    let document = document_ledger(&tab.url);
                    tab.hidden.retain(|key, _| *key == document);
                    tab.consent.clear();
                    let carried = std::mem::take(&mut tab.carried);
                    if !carried.is_empty() {
                        let entry = tab.hidden.entry(VERIFIER_LEDGER.to_owned()).or_default();
                        entry
                            .rules
                            .extend(carried.into_iter().map(|line| (line, 1)));
                    }
                }
                let state = &mut *state;
                state.lists.refresh_if_old(&state.engine);
                if let Some(packs) = &mut state.packs {
                    packs.check_if_old(&state.engine);
                }
                state.extensions.due(&state.engine);
                state.updates.due(&state.engine);
            }
            // A body Shield filtered: in the ledger with what layer 2 hid, as the page's own. A
            // document's under its address, which its page start keeps; the rest together.
            EngineEvent::BodyFiltered {
                view,
                request,
                ledger,
            } => {
                if let Some(tab) = state.tab_mut(view) {
                    let key = match request.kind {
                        ResourceKind::MainFrame => document_ledger(&request.url),
                        _ => BODY_LEDGER.to_owned(),
                    };
                    let body = tab.hidden.entry(key).or_default();
                    if request.kind == ResourceKind::MainFrame {
                        *body = Hidden::default();
                    }
                    for (rule, n) in ledger {
                        body.elements = body.elements.saturating_add(n);
                        match body.rules.iter_mut().find(|(r, _)| *r == rule) {
                            Some((_, count)) => *count = count.saturating_add(n),
                            None => body.rules.push((rule, n)),
                        }
                    }
                }
                state.push_state();
            }
            EngineEvent::Loaded {
                view,
                request,
                mime,
                bytes,
            } => state.loaded(view, &request, &mime, bytes),
            EngineEvent::Requests { view, requests } => {
                let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
                // Blocked, or answered with a stand-in: either way it never left.
                let blocked = requests.iter().filter(|(_, v)| never_left(v));
                for (request, verdict) in blocked.clone() {
                    let verdict = renegade_shield::verdict_name(verdict);
                    log::debug!("Shield: {verdict} {}", request.url);
                }
                let blocked = count(blocked.count());
                state.count_blocked(blocked);
                if let Some(tab) = state.tab_mut(view) {
                    // A new document, but not the one Shield sent the last one to (the engine
                    // redirects there, and asks about it again).
                    let documents = requests
                        .iter()
                        .filter(|(r, _)| r.kind == ResourceKind::MainFrame);
                    for (asked, verdict) in documents {
                        if tab
                            .document
                            .as_ref()
                            .is_some_and(|(_, to)| *to == asked.url)
                        {
                            continue;
                        }
                        tab.document = match verdict {
                            Verdict::Rewrite(rewrite) => {
                                rewrite.url.clone().map(|to| (asked.url.clone(), to))
                            }
                            _ => None,
                        };
                    }
                    tab.blocked = tab.blocked.saturating_add(blocked);
                    let room = LOG_MAX.saturating_sub(tab.requests.len());
                    let over = requests.len().saturating_sub(room);
                    tab.not_kept = tab.not_kept.saturating_add(count(over));
                    tab.requests.extend(requests.into_iter().take(room));
                }
            }
            // The address bar's search suggestions.
            EngineEvent::Fetched { id, result } if state.suggested(id, &result) => {}
            EngineEvent::Woken => {
                let state = &mut *state;
                state.updates.woken(&state.engine);
                state.ai_woken();
                state.translate_woken();
                state.upkeep_tick();
            }
            // The on-device translator's files (D177).
            EngineEvent::FetchProgress { id, received, .. }
                if state.translate_progress(id, received) => {}
            EngineEvent::FetchedToFile { id, ref result }
                if state.translate_fetched(id, result) => {}
            // The AI setup's installer download (M6).
            EngineEvent::FetchProgress {
                id,
                received,
                total,
            } => state.ai.progress(id, received, total),
            EngineEvent::FetchedToFile { id, result } => {
                state.ai.fetched(id, result);
            }
            EngineEvent::Fetched { id, result } => {
                let state = &mut *state;
                // SponsorBlock's lookups, the packs channel's downloads, or the lists'.
                let installed = match &mut state.packs {
                    _ if state.lookups.fetched(id, &result, Instant::now()) => None,
                    _ if state.logins.breach_fetched(id, &result) => None,
                    _ if (state.extensions).fetched(&state.engine, &state.store, id, &result) => {
                        None
                    }
                    _ if state.updates.fetched(&state.engine, id, &result) => None,
                    Some(packs) if packs.owns(id) => packs.fetched(&state.engine, id, result),
                    _ => {
                        state.lists.fetched(&state.engine, id, result);
                        None
                    }
                };
                if let Some(name) = installed {
                    state.pack_installed(&name);
                }
            }
            EngineEvent::DevTools { id, result } => {
                match state.extensions.worker_answered(id, &result) {
                    Some(true) => state.changed(),
                    Some(false) => {}
                    None => state.answered(id, result),
                }
            }
            // The location question: on its tab until answered, shown while the tab is.
            EngineEvent::PermissionAsked {
                view, id, origin, ..
            } => {
                if let Some(tab) = state.tab_mut(view) {
                    tab.asked = Some((id, origin));
                    state.changed();
                }
            }
            EngineEvent::Browsing {
                view,
                url,
                redirect,
                gesture,
            } => state.browsing(view, &url, redirect, gesture),
            EngineEvent::PermissionGone { view, id } => {
                if let Some(tab) = state
                    .tab_mut(view)
                    .filter(|t| t.asked.as_ref().is_some_and(|a| a.0 == id))
                {
                    tab.asked = None;
                    state.changed();
                }
            }
            EngineEvent::PageSource { id, html } => {
                if state.forge.as_ref().is_some_and(|f| f.capture == Some(id)) {
                    state.forge_captured(html.as_deref().unwrap_or_default());
                }
                if let (Some((persona, site)), Some(html)) =
                    (state.account_reads.remove(&id), &html)
                {
                    state.account_seen(persona, site, html);
                }
                if let Some(folder) = state.reporting.remove(&id) {
                    match html.map(|html| report::save_html(&folder, &html)) {
                        Some(Ok(())) => {}
                        Some(Err(e)) => log::warn!("the reported page's HTML was not saved: {e}"),
                        None => log::warn!("the reported page had no HTML to save"),
                    }
                }
            }
        }
        state.changed();
        state.go_home();
    }

    // On the IO thread: no lock, nothing but the shield, and a shared worker's script through
    // the body filter (identity layer 2).
    fn verdict(&self, request: &Request) -> Verdict {
        let verdict = self.shield.check(request);
        match request.kind == ResourceKind::SharedWorker && !request.identity.is_empty() {
            true => through_body_filter(verdict, request),
            false => verdict,
        }
    }

    // Station 5, on the IO thread: Shield's body filter; what it took out comes back as
    // `BodyFiltered`. A shared worker's script then gets the identity script in front.
    fn response_body(&self, request: &Request, body: &[u8]) -> Option<Filtered> {
        let filtered = self.shield.filter_body(request, body);
        if request.kind != ResourceKind::SharedWorker {
            return filtered;
        }
        let Filtered { body: kept, ledger } = filtered.unwrap_or_else(|| Filtered {
            body: body.to_vec(),
            ledger: Vec::new(),
        });
        match crate::shared_worker(request, &kept) {
            Some(body) => Some(Filtered { body, ledger }),
            None => Some(Filtered { body: kept, ledger }),
        }
    }

    // Shield's page agent (layer 2): its rules are answered at once, what it hid goes in the
    // tab's ledger.
    fn agent_message(&self, view: ViewId, frame: &Frame, message: &str) -> Option<String> {
        // The Chrome Web Store's own Add to Chrome (D93): Renegade's question instead, for the
        // listing the tab shows only (the page could name any id).
        if let Some(id) = crate::extensions::store_install(message) {
            let mut state = self.lock();
            let listing = state.tab_mut(view).map(|t| t.url.clone());
            let listing = listing.and_then(|url| crate::extensions::store_listing(&url));
            if frame.main && listing.as_deref() == Some(id.as_str()) {
                state.open_settings_at(&format!("add={id}"));
                state.changed();
            }
            return None;
        }
        // The vault's (M5): sign-ins, for its offers. Never in a burner's name.
        // And its fill list, under a login field of the top frame only.
        if let Some(heard) = renegade_vault::agent::hear(message) {
            let mut state = self.lock();
            match heard {
                VaultHeard::Focus {
                    x,
                    y,
                    width,
                    height,
                    new,
                    contact,
                } if frame.main => state.vault_focus(view, [x, y, width, height], new, contact),
                VaultHeard::Blur if frame.main && state.logins.listing().is_some() => {
                    state.hide_list();
                }
                VaultHeard::Focus { .. } | VaultHeard::Blur => {}
                heard => {
                    let persona = (state.tabs.iter().find(|t| t.view == view))
                        .filter(|_| !state.in_burner(view))
                        .map(|t| t.persona.clone());
                    if state.logins.heard(view, frame, heard, persona) {
                        state.changed();
                    }
                }
            }
            return None;
        }
        // The page translator's (D177): the page's language, and its text to translate.
        if let Some(heard) = translate::hear(message) {
            if frame.main {
                self.lock().translate_heard(view, &frame.page, heard);
            }
            return None;
        }
        match agent::hear(&self.shield, &frame.page, &frame.url, message) {
            Heard::Answer(answer) if frame.main => {
                let mut state = self.lock();
                let answer = state.ask_scroll_back(view, &frame.url, answer);
                let answer = state.ask_gist(view, answer);
                Some(state.ask_lang(view, answer))
            }
            Heard::Answer(answer) => Some(answer),
            Heard::Touched => {
                if frame.main {
                    self.lock().touched(view, &frame.url);
                }
                None
            }
            Heard::Scroll { x, y } => {
                if frame.main {
                    self.lock().scrolled(view, (x, y));
                }
                None
            }
            Heard::Hidden(hidden) => {
                let mut state = self.lock();
                if let Some(tab) = state.tab_mut(view) {
                    tab.hidden.insert(frame.id.clone(), hidden);
                    state.changed();
                }
                None
            }
            Heard::Consent(consent) => {
                log::info!(
                    "Cookie Monster: {} ({})",
                    consent.outcome.name(),
                    consent.cmp
                );
                let mut state = self.lock();
                if let Some(tab) = state.tab_mut(view) {
                    tab.consent.insert(frame.id.clone(), consent);
                    state.changed();
                }
                None
            }
            Heard::Health(mut health) if frame.main => {
                let mut state = self.lock();
                let gist = std::mem::take(&mut health.gist);
                state.gist(view, &frame.page, &gist);
                let answer = state.verify(view, &frame.page, health);
                state.check_judged(view);
                answer
            }
            Heard::Health(_) => None,
            Heard::Reinserted { rule, scripts } => {
                let mut state = self.lock();
                state.reinserted(view, &frame.page, &rule, &scripts);
                None
            }
            Heard::Segments { pack, id } => {
                let mut state = self.lock();
                Some(state.segments(&pack, &id))
            }
            Heard::Skipped {
                label,
                start,
                end,
                undone,
            } => {
                let mut state = self.lock();
                state.skipped(view, &label, start, end, undone);
                None
            }
            Heard::Nothing => None,
        }
    }
}

/// The Shield panel's lists for a tab's page: the requests that never left, by host (blocked,
/// or answered with a stand-in), and those sent to a cleaner address (`cleaned`: tracking
/// parameters taken off, a redirect tracker skipped), most first; and the elements hidden, by
/// rule.
fn panel(tab: &Tab) -> Value {
    let mut hosts: BTreeMap<(String, &str), u32> = BTreeMap::new();
    for (request, verdict) in &tab.requests {
        let what = match verdict {
            Verdict::Block => "blocked",
            Verdict::Redirect(_) => "standIn",
            Verdict::Rewrite(rewrite) if rewrite.url.is_some() => "cleaned",
            _ => continue,
        };
        let host = renegade_shield::host(&request.url).unwrap_or_default();
        *hosts.entry((host, what)).or_default() += 1;
    }
    let mut hosts: Vec<_> = hosts.into_iter().collect();
    hosts.sort_by_key(|h| std::cmp::Reverse(h.1));
    let requests: Vec<Value> = hosts
        .into_iter()
        .map(|((host, what), count)| json!({ "host": host, "what": what, "count": count }))
        .collect();
    let hidden: Vec<Value> = tab
        .hidden_rules()
        .into_iter()
        .map(|(rule, count)| json!({ "rule": rule, "count": count }))
        .collect();
    json!({
        "requests": requests,
        "notKept": tab.not_kept,
        "hidden": hidden,
        "framesStopped": tab.stopped_frames(),
        "consent": tab.consents(),
    })
}

/// Blocked, or answered with a stand-in: the request never left.
fn never_left(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Block | Verdict::Redirect(_))
}

/// A shared worker's script that is sent goes through the body filter, which puts the identity
/// script in front of it (layer 2). Sent with the cookies only to the page's own site: the engine
/// leaves a changed request's cookies to us (found in M2), and a script from another site's
/// frame must not get what the engine's own third-party blocking would have kept back.
fn through_body_filter(verdict: Verdict, request: &Request) -> Verdict {
    match verdict {
        Verdict::Allow => Verdict::Rewrite(renegade_engine::Rewrite {
            cookies: renegade_shield::site(&request.url)
                .is_some_and(|s| renegade_shield::site(&request.page) == Some(s)),
            filter_body: true,
            ..Default::default()
        }),
        Verdict::Rewrite(rewrite) => Verdict::Rewrite(renegade_engine::Rewrite {
            filter_body: true,
            ..rewrite
        }),
        never_sent => never_sent,
    }
}

/// A recipe's `asked` pattern for a document's address: its host (without a port) and path,
/// with any query (`https://news.example:8080/a?x=1` → `*://news.example/a?*`).
fn asked_pattern(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let place = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = place.split_at(place.find('/').unwrap_or(place.len()));
    let host = host.split(':').next().unwrap_or_default();
    let path = if path.is_empty() { "/" } else { path };
    format!("*://{host}{path}?*")
}

/// What a new user stylesheet holds, so the file says what it is for.
const USER_CSS_START: &str = "/* Renegade's own pages read this file after their stylesheets: \
     the shell, Settings, the new tab. Delete it for the default look. */\n";

/// Shows `file` selected in its folder, in Explorer. Not in tests.
fn reveal(file: &Path) {
    #[cfg(not(test))]
    {
        use std::os::windows::process::CommandExt;
        // A profile path holds no quotes; Explorer wants the path itself quoted.
        let spawned = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", file.display()))
            .spawn();
        if let Err(e) = spawned {
            log::warn!("cannot show {}: {e}", file.display());
        }
    }
    #[cfg(test)]
    let _ = file;
}

/// Settings › General, "Default browser" (D166): whether the installer registered Renegade
/// (the portable copy and a development build are not), and whether it is the default.
fn default_browser() -> Value {
    let (registered, default) = crate::hardware::default_browser();
    json!({ "registered": registered, "default": default })
}

/// Opens Settings › Default apps at Renegade's page. Not in tests.
fn open_default_apps() {
    #[cfg(not(test))]
    if let Err(e) = std::process::Command::new("explorer")
        .arg("ms-settings:defaultapps?registeredAppUser=Renegade")
        .spawn()
    {
        log::warn!("cannot open Windows' default apps: {e}");
    }
}

/// Settings may be read and changed only by the settings and welcome pages themselves: the
/// request must come from the top frame of a tab showing that very page. Web pages cannot even
/// send it (the scheme is isolated); this keeps out Renegade's other pages too.
fn from_own_page(request: &PageRequest, host: &str) -> bool {
    request.main_frame && pages::split(&request.frame_url).is_some_and(|(page, _)| page == host)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    NextTab,
    PreviousTab,
    SelectTab(usize),
    LastTab,
    NewTab,
    /// Ctrl+N: a new window (D140).
    NewWindow,
    CloseTab,
    FocusAddress,
    /// Between the shell and the tab that shows.
    SwitchFocus,
    /// On the page of the tab that shows, wherever the keyboard is.
    Page(PageCommand),
    ToggleFullscreen,
    /// Ctrl+D: the showing page bookmarked, or its bookmark deleted.
    Bookmark,
    /// Ctrl+Shift+N: a new tab in a new burner.
    NewBurnerTab,
    /// Ctrl+Shift+Delete: the Scrub button, the site's default preset.
    Scrub,
    /// Ctrl+Shift+A: the account chip's persona switcher.
    PersonaSwitcher,
    /// Ctrl+Shift+B: hides or shows the sidebar (the tab strip, with tabs along the top).
    ToggleSidebar,
    /// Ctrl+Shift+PgUp and PgDn, Alt+Shift+Right and Left: the showing tab up or down among its
    /// siblings, under the one above it, or out of its trail.
    MoveTab(tab_tree::Step),
    /// Ctrl+Shift+T: the tab or window closed last opens again (D167).
    ReopenClosed,
    /// Alt+1 to Alt+9: the window shows the space at that place (D171).
    Space(usize),
    /// Ctrl+J: the downloads page (D172).
    Downloads,
    /// Back, forward, reload, stop: the toolbar's buttons.
    Nav(Nav),
    /// The showing tab again, in a new tab after it (D174).
    Duplicate,
}

// Windows virtual-key codes. Letters and digits are their ASCII capitals.
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_DELETE: u16 = 0x2E;
const VK_PRIOR: u16 = 0x21;
const VK_NEXT: u16 = 0x22;
const VK_LEFT: u16 = 0x25;
const VK_RIGHT: u16 = 0x27;
const VK_0: u16 = 0x30;
const VK_1: u16 = 0x31;
const VK_8: u16 = 0x38;
const VK_9: u16 = 0x39;
const VK_A: u16 = 0x41;
const VK_B: u16 = 0x42;
const VK_D: u16 = 0x44;
const VK_F: u16 = 0x46;
const VK_J: u16 = 0x4A;
const VK_K: u16 = 0x4B;
const VK_L: u16 = 0x4C;
const VK_N: u16 = 0x4E;
const VK_P: u16 = 0x50;
const VK_T: u16 = 0x54;
const VK_W: u16 = 0x57;
const VK_NUMPAD0: u16 = 0x60;
const VK_ADD: u16 = 0x6B;
const VK_SUBTRACT: u16 = 0x6D;
const VK_R: u16 = 0x52;
const VK_F4: u16 = 0x73;
const VK_F5: u16 = 0x74;
const VK_F6: u16 = 0x75;
const VK_F11: u16 = 0x7A;
/// The key with + on it next to 0 (= on US keyboards), and the one with -.
const VK_OEM_PLUS: u16 = 0xBB;
const VK_OEM_MINUS: u16 = 0xBD;

/// The browsers on this computer to import from.
fn import_sources() -> Vec<import::Source> {
    let dir = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .unwrap_or_default()
    };
    import::sources(&dir("LOCALAPPDATA"), &dir("APPDATA"))
}

/// The shortcuts Settings can rebind: the name the setting keeps, what Settings calls it.
const REBINDABLE: [(&str, &str, Command); 38] = [
    ("nextTab", "Next tab", Command::NextTab),
    ("previousTab", "Previous tab", Command::PreviousTab),
    ("newTab", "New tab", Command::NewTab),
    ("newWindow", "New window", Command::NewWindow),
    ("burnerTab", "New burner tab", Command::NewBurnerTab),
    ("closeTab", "Close the tab", Command::CloseTab),
    (
        "reopenClosed",
        "Reopen the closed tab or window",
        Command::ReopenClosed,
    ),
    ("address", "Address bar", Command::FocusAddress),
    ("switchFocus", "Address bar or page", Command::SwitchFocus),
    ("find", "Find in the page", Command::Page(PageCommand::Find)),
    ("print", "Print", Command::Page(PageCommand::Print)),
    ("zoomIn", "Zoom in", Command::Page(PageCommand::ZoomIn)),
    ("zoomOut", "Zoom out", Command::Page(PageCommand::ZoomOut)),
    (
        "zoomReset",
        "Actual size",
        Command::Page(PageCommand::ZoomReset),
    ),
    ("fullscreen", "Full screen", Command::ToggleFullscreen),
    ("bookmark", "Bookmark the page", Command::Bookmark),
    ("downloads", "Downloads", Command::Downloads),
    ("scrub", "Scrub the site", Command::Scrub),
    ("personas", "Persona switcher", Command::PersonaSwitcher),
    (
        "sidebar",
        "Hide or show the sidebar",
        Command::ToggleSidebar,
    ),
    ("moveTabUp", "Move the tab up", Command::MoveTab(Step::Up)),
    (
        "moveTabDown",
        "Move the tab down",
        Command::MoveTab(Step::Down),
    ),
    (
        "moveTabIn",
        "Move the tab under the one above",
        Command::MoveTab(Step::In),
    ),
    (
        "moveTabOut",
        "Move the tab out of its trail",
        Command::MoveTab(Step::Out),
    ),
    ("space1", "Space 1", Command::Space(0)),
    ("space2", "Space 2", Command::Space(1)),
    ("space3", "Space 3", Command::Space(2)),
    ("space4", "Space 4", Command::Space(3)),
    ("space5", "Space 5", Command::Space(4)),
    ("space6", "Space 6", Command::Space(5)),
    ("space7", "Space 7", Command::Space(6)),
    ("space8", "Space 8", Command::Space(7)),
    ("space9", "Space 9", Command::Space(8)),
    ("back", "Back", Command::Nav(Nav::Back)),
    ("forward", "Forward", Command::Nav(Nav::Forward)),
    ("reload", "Reload", Command::Nav(Nav::Reload)),
    ("stop", "Stop loading", Command::Nav(Nav::Stop)),
    ("duplicate", "Duplicate the tab", Command::Duplicate),
];

/// A key rebound in Settings first; then Chrome's, unless its command was given another key.
fn command_for(key: Key, shortcuts: &keys::Bindings) -> Option<Command> {
    if let Some(name) = shortcuts.name_of(key) {
        return REBINDABLE.iter().find(|r| r.0 == name).map(|r| r.2);
    }
    let command = shortcut(key)?;
    let rebound = (REBINDABLE.iter()).any(|r| r.2 == command && shortcuts.get(r.0).is_some());
    (!rebound).then_some(command)
}

/// The keys `shortcut` gives `command`, as Settings shows them.
fn default_keys(command: Command) -> Vec<String> {
    let mut found = Vec::new();
    for code in 1..=0xFE {
        for bits in 0..8u8 {
            let key = Key {
                code,
                ctrl: bits & 1 != 0,
                shift: bits & 2 != 0,
                alt: bits & 4 != 0,
            };
            if shortcut(key) == Some(command) {
                found.push(keys::label(key));
            }
        }
    }
    found
}

/// Chrome's keys for the same things, so hands that know Chrome keep working.
fn shortcut(key: Key) -> Option<Command> {
    use Command::*;
    let Key {
        code,
        ctrl,
        shift,
        alt,
    } = key;
    Some(match (ctrl, shift, alt, code) {
        (true, false, false, VK_TAB | VK_NEXT) => NextTab,
        (true, true, false, VK_TAB) | (true, false, false, VK_PRIOR) => PreviousTab,
        (true, false, false, VK_1..=VK_8) => SelectTab(usize::from(code - VK_1)),
        (true, false, false, VK_9) => LastTab,
        (true, false, false, VK_T) => NewTab,
        (true, false, false, VK_N) => NewWindow,
        (true, false, false, VK_W | VK_F4) => CloseTab,
        // Ctrl+K: find anything, which the address bar is (docs/specs/tabs-and-omnibox.md).
        (true, false, false, VK_L | VK_K) | (false, false, true, VK_D) => FocusAddress,
        (false, _, false, VK_F6) => SwitchFocus,
        (true, false, false, VK_F) => Page(PageCommand::Find),
        (true, false, false, VK_P) => Page(PageCommand::Print),
        (true, _, false, VK_OEM_PLUS | VK_ADD) => Page(PageCommand::ZoomIn),
        (true, false, false, VK_OEM_MINUS | VK_SUBTRACT) => Page(PageCommand::ZoomOut),
        (true, false, false, VK_0 | VK_NUMPAD0) => Page(PageCommand::ZoomReset),
        (false, false, false, VK_F11) => ToggleFullscreen,
        (true, false, false, VK_D) => Bookmark,
        (true, true, false, VK_N) => NewBurnerTab,
        (true, true, false, VK_DELETE) => Scrub,
        (true, true, false, VK_A) => PersonaSwitcher,
        (true, true, false, VK_B) => ToggleSidebar,
        (true, true, false, VK_T) => ReopenClosed,
        (true, false, false, VK_J) => Downloads,
        (false, false, true, VK_LEFT) => Nav(renegade_engine::Nav::Back),
        (false, false, true, VK_RIGHT) => Nav(renegade_engine::Nav::Forward),
        (false, false, false, VK_F5) | (true, false, false, VK_R) => {
            Nav(renegade_engine::Nav::Reload)
        }
        // Not Ctrl+Alt: that is AltGr, which types # $ { [ on many keyboards (D171).
        (false, false, true, VK_1..=VK_9) => Space(usize::from(code - VK_1)),
        // Chrome's keys for moving a tab; Alt+Shift+arrows for the tree, as outliners do.
        (true, true, false, VK_PRIOR) => MoveTab(Step::Up),
        (true, true, false, VK_NEXT) => MoveTab(Step::Down),
        (false, true, true, VK_RIGHT) => MoveTab(Step::In),
        (false, true, true, VK_LEFT) => MoveTab(Step::Out),
        _ => return None,
    })
}

impl<E: Engine> State<E> {
    /// The saved tabs come back, then the command line's; the welcome page shows once.
    fn start(&mut self) {
        upkeep::tick(self.engine.waker());
        self.engine.set_secure_dns(self.secure_dns);
        self.engine.set_keep_running(&self.keep_running);
        self.push_gestures();
        // Sites paused, or in truth mode, in an earlier run: the renderers know nothing until told.
        let state = self.page_state();
        if !state.is_empty() {
            self.engine.set_page_state(&state);
        }
        self.expire_history();
        let mut start = self.start.take().unwrap_or_default();
        // Every window saved comes back, in its order; what opens besides them opens in the
        // last, the one in front. The parked spaces wait (D171).
        let (parked, windows): (Vec<Session>, Vec<Session>) = std::mem::take(&mut start.session)
            .into_iter()
            .partition(|s| s.parked);
        self.parked = parked;
        let mut windows = windows.into_iter();
        let (mut active, mut last) = self.restore_window(windows.next().unwrap_or_default());
        for session in windows {
            self.show_first(active, last);
            (active, last) = self.restore_window(session);
        }
        for (i, url) in start.urls.into_iter().enumerate() {
            if i == 0 {
                active = self.tabs.len();
            }
            self.add_titled_tab(url, String::new(), last.clone());
        }
        if start.show_welcome {
            active = self.tabs.len();
            self.add_titled_tab(pages::WELCOME_URL.into(), String::new(), last.clone());
            self.store.set(WELCOME_SHOWN, &true);
        }
        self.show_first(active, last);
        self.settle_parked();
        self.lists.refresh(&self.engine);
        if let Some(packs) = &mut self.packs {
            packs.check_if_old(&self.engine);
        }
    }

    /// Opens a window as `session` saved it, with its tabs (none shown yet). Returns the index
    /// of the tab that showed in it, and the persona of that tab: what opens besides the saved
    /// tabs opens as the persona last active.
    fn restore_window(&mut self, session: Session) -> (usize, String) {
        let bounds = session.window.map(|w| WindowBounds {
            x: w.x,
            y: w.y,
            width: w.width,
            height: w.height,
            maximized: w.maximized,
            screen: w.screen.map(|[x, y, width, height]| Rect {
                x,
                y,
                width,
                height,
            }),
        });
        self.open_window(bounds);
        if let Some(w) = session.window {
            self.strip = w.strip.unwrap_or(self.strip_default);
            self.sidebar_width = w.sidebar_width;
        }
        // Its space, or one of its own: the first start with spaces makes "Main" (D171).
        self.space = session.space;
        self.ensure_space();
        // Tabs come back as the persona they had (one since deleted: the first).
        let last = session
            .tabs
            .get(session.active)
            .map(|t| self.known_persona(&t.persona))
            .unwrap_or_else(|| self.first_persona());
        let mut restored: Vec<ViewId> = Vec::new();
        // The saved groups' ids, and the ones they have now.
        let mut groups: HashMap<i64, u64> = HashMap::new();
        for saved in session.tabs {
            let persona = self.known_persona(&saved.persona);
            let group = saved.group.map(|g| self.saved_group(&mut groups, &g));
            self.add_titled_tab(saved.url, saved.title, persona);
            if let Some(tab) = self.tabs.last_mut() {
                tab.next_kind = Some(Kind::Restored);
                tab.parent = saved.parent.and_then(|p| restored.get(p).copied());
                tab.pinned = saved.pinned;
                tab.trail = saved.trail;
                tab.group = group;
                // Not known (saved before it was kept): from now.
                if saved.last_viewed > 0 {
                    tab.viewed = saved.last_viewed;
                }
                tab.scroll = saved.scroll;
                tab.scroll_back = scroll_back(&tab.url, saved.scroll);
                restored.push(tab.view);
            }
        }
        (session.active, last)
    }

    /// Shows tab `active` of this window, just restored, or a new tab as `persona` if it has
    /// none.
    fn show_first(&mut self, active: usize, persona: String) {
        if self.tabs.is_empty() {
            self.add_titled_tab(pages::NEW_TAB_URL.into(), String::new(), persona);
        }
        // Nothing showed before: no tab to hide.
        self.active = active.min(self.tabs.len() - 1);
        self.select(self.active);
        // Starting on a new tab, typing goes to the address bar (the shell focuses its field once
        // it has loaded and sees that tab is showing).
        if self.tabs[self.active].url == pages::NEW_TAB_URL {
            self.focus_address();
        }
    }

    /// A new version of pack `name` was installed: Shield's data and the site fixes are loaded
    /// at once (rolled back if they fail); the other packs, and the parts of `shield-core` read
    /// only at start (its recipe limits, wall loaders and script stand-ins), from the next start.
    fn pack_installed(&mut self, name: &str) {
        let Some(packs) = &mut self.packs else {
            return;
        };
        match name {
            "shield-core" => match packs.load(name, packs::ShieldCore::parse) {
                Ok(core) => core.apply(&self.lists.shield),
                Err(e) => log::error!("the shield-core pack: {e:#}"),
            },
            "sites" => {
                let limits = self.recipes.limits().clone();
                match packs.load(name, |f| packs::sites(f, &limits)) {
                    Ok(sites) => {
                        for site in &sites {
                            if let Err(e) = self.recipes.install(&self.store, site) {
                                log::warn!("a recipe of the {name} pack was refused: {e}");
                            }
                        }
                        self.recipes.apply(&self.lists.shield);
                    }
                    Err(e) => log::error!("the {name} pack: {e:#}"),
                }
            }
            _ => log::info!("pack {name} is used from the next start"),
        }
        self.changed();
    }

    /// The tab of `view`, or the tab waiting to take a tab's place (`move_tab`): its page loads
    /// meanwhile; or Upkeep's hidden view (D148).
    /// In any window: an event of one window may act on a tab of another.
    fn tab_mut(&mut self, view: ViewId) -> Option<&mut Tab> {
        if self.is_check(view) {
            return self.check.as_mut().map(|c| &mut *c.tab);
        }
        self.all_tabs_mut().find_map(|t| match t.view == view {
            true => Some(t),
            false => t.moving_to.as_deref_mut().filter(|next| next.view == view),
        })
    }

    /// The tab of `view`, as [`State::tab_mut`] finds it.
    fn tab_ref(&self, view: ViewId) -> Option<&Tab> {
        let check = self
            .check
            .as_ref()
            .map(|c| &*c.tab)
            .filter(|t| t.view == view);
        let found = self.all_tabs().find_map(|t| match t.view == view {
            true => Some(t),
            false => t.moving_to.as_deref().filter(|next| next.view == view),
        });
        found.or(check)
    }

    fn active_view(&self) -> Option<ViewId> {
        self.tabs.get(self.active).map(|t| t.view)
    }

    /// The first persona's id: the persona of tabs that have no other.
    fn first_persona(&self) -> String {
        self.personas
            .first()
            .map_or(renegade_personas::FIRST, |p| p.id.as_str())
            .to_owned()
    }

    /// `id` if it is a persona's, or else the first persona's.
    fn known_persona(&self, id: &str) -> String {
        match self.personas.iter().any(|p| p.id == id) {
            true => id.to_owned(),
            false => self.first_persona(),
        }
    }

    /// The persona of the showing tab: a new tab continues as whoever the user was just being
    /// (personas.md, Part 2).
    fn current_persona(&self) -> String {
        match self.tabs.get(self.active) {
            Some(tab) => tab.persona.clone(),
            None => self.first_persona(),
        }
    }

    /// Adds a hidden tab at the end, as the showing tab's persona.
    fn add_tab(&mut self, url: String) {
        let persona = self.current_persona();
        self.add_titled_tab(url, String::new(), persona);
    }

    /// A tab with its title known before its page loads (a saved tab), as `persona`.
    fn add_titled_tab(&mut self, url: String, title: String, persona: String) {
        let tab = self.make_tab(url, title, persona);
        self.tabs.push(tab);
    }

    /// A new hidden tab's view and state.
    fn make_tab(&mut self, url: String, title: String, persona: String) -> Tab {
        let burner = self.personas.iter().any(|p| p.id == persona && p.burner);
        // Identity layer 1: the engine works out each site's overrides from the persona's key.
        let identity = self
            .personas
            .iter()
            .find(|p| p.id == persona)
            .map(Persona::carried)
            .unwrap_or_default();
        let view = self.engine.create_view(ViewOptions {
            url: url.clone(),
            persona: persona.clone(),
            burner,
            identity,
            bounds: self.content,
            visible: false,
            window: self.shell.unwrap_or_default(),
            agent_data: agent::start_data(&self.lists.shield),
            page_rules: self.lists.shield.page_rules(),
        });
        Tab {
            view,
            title,
            url,
            persona,
            moving_to: None,
            parent: None,
            pinned: false,
            trail: None,
            group: None,
            muted: false,
            loading: true,
            can_go_back: false,
            can_go_forward: false,
            zoom: 100,
            requests: Vec::new(),
            not_kept: 0,
            blocked: 0,
            hidden: HashMap::new(),
            consent: HashMap::new(),
            text: 0,
            started: 0,
            reloads: (String::new(), 0),
            document: None,
            carried: Vec::new(),
            next_kind: None,
            viewed: now(),
            lazy: false,
            asked: None,
            chain: Default::default(),
            scroll: (0, 0),
            scroll_back: None,
        }
    }

    /// The tab `index`'s parent's index.
    fn parent_index(&self, index: usize) -> Option<usize> {
        let parent = self.tabs.get(index)?.parent?;
        self.tabs.iter().position(|t| t.view == parent)
    }

    /// The tabs above tab `index` in its trail, nearest first.
    fn ancestors(&self, index: usize) -> Vec<usize> {
        let mut up = Vec::new();
        let mut at = index;
        // Bounded: a loop in the tree (which nothing makes) cannot hang the browser.
        while let Some(parent) = self.parent_index(at).filter(|_| up.len() < self.tabs.len()) {
            up.push(parent);
            at = parent;
        }
        up
    }

    /// The root of tab `index`'s trail.
    fn root(&self, index: usize) -> usize {
        self.ancestors(index).last().copied().unwrap_or(index)
    }

    /// Where a tab opened from tab `from` goes: after `from` and everything below it.
    fn child_slot(&self, from: usize) -> usize {
        let mut at = from + 1;
        while at < self.tabs.len() && self.ancestors(at).contains(&from) {
            at += 1;
        }
        at
    }

    /// Puts `tab` at `index`; the showing tab stays the one showing.
    fn insert_tab(&mut self, index: usize, tab: Tab) {
        if index <= self.active && !self.tabs.is_empty() {
            self.active += 1;
        }
        self.tabs.insert(index, tab);
    }

    /// The children of `view` (gone, or replaced) become `parent`'s; the first takes `trail`.
    fn reparent(&mut self, view: ViewId, parent: Option<ViewId>, mut trail: Option<String>) {
        for tab in self.tabs.iter_mut().filter(|t| t.parent == Some(view)) {
            tab.parent = parent;
            if parent.is_none() {
                tab.trail = trail.take();
            }
        }
    }

    /// Pins or unpins tab `index`: to the end of the pinned row, or back to the start of the
    /// rest, out of its trail either way (its children move up to its parent).
    fn pin(&mut self, index: usize, pinned: bool) {
        if self.tabs.get(index).is_none_or(|t| t.pinned == pinned) {
            return;
        }
        let showing = self.active_view();
        let mut tab = self.tabs.remove(index);
        self.reparent(tab.view, tab.parent, tab.trail.take());
        (tab.parent, tab.pinned) = (None, pinned);
        let at = self.tabs.iter().take_while(|t| t.pinned).count();
        self.tabs.insert(at, tab);
        let showing = showing.and_then(|v| self.tabs.iter().position(|t| t.view == v));
        self.active = showing.unwrap_or(0);
    }

    /// What tab `index`'s trail is called: the user's name for it, or the search that started
    /// it, or the place it started at, or its first page's title.
    fn trail_name(&self, index: usize) -> String {
        let tab = &self.tabs[index];
        tab.trail
            .clone()
            .or_else(|| self.engines.query_of(&tab.url))
            .or_else(|| self.history.place_name(&tab.url))
            .unwrap_or_else(|| tab.title.clone())
    }

    /// Mutes `view` again if the user muted its tab: Chromium unmutes a tab whose page moves to
    /// another site (its sound setting's observer, on every finished navigation), since the
    /// engine's mute carries no reason it respects (D164). Muting a muted tab does nothing.
    fn keep_muted(&mut self, view: ViewId) {
        if self.tab_mut(view).is_some_and(|t| t.muted) {
            self.engine.page_command(view, PageCommand::Mute);
        }
    }

    /// Moves tab `index` to `persona`: its page loads again, in that persona's jar. A view's jar
    /// is fixed when it is made, so a new view is made for it, hidden (first: the engine closes
    /// the window with its last tab), the old one closes, and once it is gone `closed` puts the
    /// new one in its place. A page that asks "Leave site?" and is told to stay keeps the tab as
    /// it was. ponytail: its replacement then waits, hidden, until the window closes; nothing
    /// reports that answer (S6).
    fn move_tab(&mut self, index: usize, persona: String) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if tab.persona == persona || tab.moving_to.is_some() {
            return;
        }
        let (url, title, old) = (tab.url.clone(), tab.title.clone(), tab.view);
        let mut next = self.make_tab(url, title, persona);
        // The same page again, in another jar: for the history, a reload.
        next.next_kind = Some(Kind::Reload);
        self.tabs[index].moving_to = Some(Box::new(next));
        self.engine.close_view(old);
    }

    /// Makes a persona (personas.md, Part 3), keeps it unless it is a burner, and returns its
    /// id.
    fn new_persona(&mut self, burner: bool) -> Option<String> {
        let identity = self.identity.as_ref()?;
        let persona = match Persona::new(identity, None, burner, &self.personas) {
            Ok(persona) => persona,
            Err(e) => {
                log::error!("could not make a persona: {e}");
                return None;
            }
        };
        if let Some(stored) = persona.stored() {
            self.store.save_persona(stored);
        }
        let id = persona.id.clone();
        self.personas.push(persona);
        Some(id)
    }

    /// Saves a regular persona's edited identity and its symbol (Settings › Personas, D158),
    /// checked ([`renegade_personas::check_character`], [`renegade_personas::valid_symbol`]; an
    /// empty symbol is none). Tabs opened afterwards carry the identity; open tabs keep the one
    /// they were made with (the engine is given it with the view). The symbol shows at once.
    fn set_character(&mut self, body: &Value) -> Value {
        let id = body["persona"].as_str().unwrap_or_default();
        let Some(persona) = (self.personas.iter_mut()).find(|p| p.id == id && !p.burner) else {
            return json!({ "error": "No such persona." });
        };
        let character: Character = match serde_json::from_value(body["character"].clone()) {
            Ok(character) => character,
            Err(_) => return json!({ "error": "Every field needs a value." }),
        };
        if let Err(e) = renegade_personas::check_character(&character) {
            return json!({ "error": e });
        }
        let symbol = body["symbol"].as_str().unwrap_or_default().trim();
        if !symbol.is_empty() && !renegade_personas::valid_symbol(symbol) {
            return json!({ "error": "The symbol must be one emoji or symbol." });
        }
        persona.character = character;
        persona.symbol = symbol.to_owned();
        if let Some(stored) = persona.stored() {
            self.store.save_persona(stored);
        }
        self.push_state();
        json!({ "ok": true })
    }

    /// Once a page of a site the identity pack knows has loaded, reads which account it is
    /// signed in as (personas.md, "Knowing the account name"). ponytail: the vault's username
    /// for the site, the spec's first source, comes with the vault (M5).
    fn read_account(&mut self, view: ViewId) {
        let Some(tab) = self.tab_mut(view) else {
            return;
        };
        let (persona, url) = (tab.persona.clone(), tab.url.clone());
        let Some(site) = renegade_shield::site(&url).filter(|s| self.account_hints.knows(s)) else {
            return;
        };
        let id = self.engine.page_source(view);
        self.account_reads.insert(id, (persona, site));
    }

    /// `persona`'s page of `site` was read: keeps the account it names, if any. A page that names
    /// none changes nothing (it may be one that does not say). A burner's account is kept in
    /// memory only.
    fn account_seen(&mut self, persona: String, site: String, html: &str) {
        let Some(account) = self.account_hints.read(&site, html) else {
            return;
        };
        // The vault's username is surer than a page's hint (personas.md): it stays this run.
        if self.vault_named.contains(&(persona.clone(), site.clone())) {
            return;
        }
        self.name_account(persona, site, account);
    }

    /// The vault saved or filled a login in a tab: its username is the account the tab's persona
    /// has on that site (personas.md, "Knowing the account name", the first source).
    fn name_from_vault(&mut self) {
        for (view, site, username) in self.logins.take_named() {
            let persona = self
                .tabs
                .iter()
                .find(|t| t.view == view)
                .map(|t| t.persona.clone());
            if let Some(persona) = persona {
                self.vault_named.insert((persona.clone(), site.clone()));
                self.name_account(persona, site, username);
            }
        }
    }

    /// `persona` is signed in as `account` on `site`: kept (in memory only for a burner), shown,
    /// and the name of a persona made by "Sign in with another account".
    fn name_account(&mut self, persona: String, site: String, account: String) {
        let burner = self.personas.iter().any(|p| p.id == persona && p.burner);
        if !burner {
            self.store.save_persona_site(PersonaSite {
                persona: persona.clone(),
                site: site.clone(),
                account: account.clone(),
                last_seen: now(),
            });
        }
        // "Sign in with another account": the new persona is named after the account.
        if self.name_after_account.remove(&persona)
            && let Some(p) = self.personas.iter_mut().find(|p| p.id == persona)
        {
            p.label.clone_from(&account);
            p.glyph = account
                .chars()
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .collect();
            if let Some(stored) = p.stored() {
                self.store.save_persona(stored);
            }
        }
        self.accounts.insert((persona, site), account);
    }

    /// The agent's answer to a restored tab's page starting at `url` (`answer`) says where to
    /// scroll back to, once: in the answer to `start` of the first page the tab starts, and only
    /// at the address it was put away at. Never in a burner (none is restored).
    fn ask_scroll_back(&mut self, view: ViewId, url: &str, answer: String) -> String {
        let Some(tab) = self.tab_mut(view) else {
            return answer;
        };
        let Some((at, (x, y))) = tab.scroll_back.take() else {
            return answer;
        };
        match serde_json::from_str::<Value>(&answer) {
            Ok(mut start) if at == url && start.get("generic").is_some() => {
                start["scroll"] = json!([x, y]);
                start.to_string()
            }
            // Not the answer to `start` (the generic rules for its names): that one is still to
            // come.
            Ok(_) if at == url => {
                tab.scroll_back = Some((at, (x, y)));
                answer
            }
            _ => answer,
        }
    }

    /// Tab `view`'s page is scrolled to `scroll` now, as its agent says: the session keeps it.
    /// A burner's is not kept (nothing of a burner is).
    fn scrolled(&mut self, view: ViewId, scroll: (i32, i32)) {
        if self.in_burner(view) {
            return;
        }
        if let Some(tab) = self.tab_mut(view) {
            tab.scroll = scroll;
            self.save_session();
        }
    }

    /// The agent's answer to a tab's page starting (`answer`, where it verifies the page) asks
    /// for the page gist too when the AI may embed it (D144). Never in a burner.
    fn ask_gist(&self, view: ViewId, answer: String) -> String {
        if !self.ai.wants_gist() || self.in_burner(view) || self.is_check(view) {
            return answer;
        }
        match serde_json::from_str::<Value>(&answer) {
            Ok(mut start) if start["verify"] == true => {
                start["gist"] = Value::Bool(true);
                start.to_string()
            }
            _ => answer,
        }
    }

    /// The page gist the agent of `view` read, for its page: embedded by the AI when the
    /// history keeps the page (D144). A burner's never is (nor kept by the history).
    fn gist(&mut self, view: ViewId, page: &str, gist: &str) {
        if gist.is_empty() || self.in_burner(view) {
            return;
        }
        if let Some(kept) = self.history.recallable(page) {
            let (url, title) = (kept.url.clone(), kept.title.clone());
            self.ai.gist(&url, &title, gist, &self.engine);
        }
    }

    /// Whether `view` is a tab of a burner.
    fn in_burner(&self, view: ViewId) -> bool {
        let persona = self.tab_ref(view).map(|t| &t.persona);
        self.personas
            .iter()
            .any(|p| p.burner && Some(&p.id) == persona)
    }

    /// A burner is gone with its last tab (personas.md, Burner personas); the engine drops its
    /// jar with that tab.
    fn forget_spent_burners(&mut self) {
        let spent: Vec<String> = (self.personas.iter())
            .filter(|p| p.burner)
            .filter(|p| {
                !self.all_tabs().any(|t| {
                    t.persona == p.id || t.moving_to.as_ref().is_some_and(|n| n.persona == p.id)
                })
            })
            .map(|p| p.id.clone())
            .collect();
        self.personas.retain(|p| !spent.contains(&p.id));
        // Their downloads go with them (the files stay).
        self.downloads
            .forget_burners(|persona| !spent.iter().any(|s| s == persona));
    }

    /// A new tab on the new-tab page, with the address bar ready for typing.
    fn new_tab(&mut self) {
        let persona = self.new_tab_persona();
        self.add_titled_tab(pages::NEW_TAB_URL.into(), String::new(), persona);
        self.select(self.tabs.len() - 1);
        self.focus_address();
    }

    /// Settings › Shortcuts: each command, its keys, whether it was rebound.
    /// The key that runs the shortcut `name` now: the one it was given, else its first own one.
    fn key_of(&self, name: &str) -> Option<String> {
        if let Some(key) = self.shortcuts.get(name) {
            return Some(keys::label(key));
        }
        let command = REBINDABLE.iter().find(|r| r.0 == name)?.2;
        default_keys(command).into_iter().next()
    }

    fn shortcut_list(&self) -> Value {
        let rows = REBINDABLE.iter().map(|&(name, label, command)| {
            let rebound = self.shortcuts.get(name);
            let shown = rebound.map_or_else(|| default_keys(command), |k| vec![keys::label(k)]);
            json!({ "name": name, "label": label, "keys": shown, "rebound": rebound.is_some(),
                    "recording": self.recording == Some(name) })
        });
        Value::Array(rows.collect())
    }

    /// While Settings › Shortcuts waits for a key: the next one pressed on the settings page,
    /// with Ctrl or Alt or a function key, is that command's. Esc gives up. True while waiting.
    fn record_shortcut(&mut self, view: ViewId, key: Key) -> bool {
        let on_settings =
            (self.tabs.iter()).any(|t| t.view == view && pages::is_page(&t.url, "settings"));
        let Some(name) = self.recording.filter(|_| on_settings) else {
            return false;
        };
        if key.code == VK_ESCAPE {
            self.recording = None;
        } else if keys::bindable(key) {
            self.shortcuts.set(name, key);
            self.store.set(SHORTCUTS, &self.shortcuts.to_text());
            self.recording = None;
        }
        true
    }

    /// Ctrl+Shift+N: like Ctrl+T, in a burner of its own (personas.md, Burner personas).
    fn new_burner_tab(&mut self) {
        let Some(persona) = self.new_persona(true) else {
            return;
        };
        self.add_titled_tab(pages::NEW_TAB_URL.into(), String::new(), persona);
        self.select(self.tabs.len() - 1);
        self.focus_address();
    }

    /// The extensions' badges for the showing tab (none in a burner's).
    fn refresh_badges(&mut self) {
        if let Some(view) = self.active_view().filter(|&v| !self.in_burner(v)) {
            self.extensions.refresh(&self.engine, view);
        }
    }

    /// Shows tab `index`, hides the one that showed, and gives the new one focus.
    fn select(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index).map(|t| t.view) else {
            return;
        };
        let old = self.active_view();
        self.active = index;
        self.hide_list();
        if self.peek.as_ref().is_some_and(|p| p.tab.view != tab) {
            self.close_peek(false);
        }
        self.show(tab);
        self.refresh_badges();
        if let (Some((left, right)), Some(old)) = (self.split, old) {
            if tab == left || tab == right {
                return;
            }
            self.split = Some(if old == left {
                (tab, right)
            } else {
                (left, tab)
            });
            self.place_all();
        }
        if let Some(old) = old.filter(|&old| old != tab) {
            if let Some(left) = self.tab_mut(old) {
                left.viewed = now();
            }
            self.engine.set_visible(old, false);
            self.history.shown(old.0, false, now());
            // A page in full screen that no longer shows leaves it.
            if self.page_fullscreen == Some(old) {
                self.engine.exit_page_fullscreen(old);
            }
        }
    }

    /// Where tab `view` goes: half the page area, left or right, when it is in a split view;
    /// all of it otherwise.
    fn bounds_of(&self, view: ViewId) -> Rect {
        let c = self.content;
        let half = c.width / 2;
        match self.split {
            Some((left, _)) if left == view => Rect { width: half, ..c },
            Some((_, right)) if right == view => Rect {
                x: c.x + half,
                width: c.width - half,
                ..c
            },
            _ => c,
        }
    }

    fn place_all(&self) {
        for tab in &self.tabs {
            self.engine.set_bounds(tab.view, self.bounds_of(tab.view));
        }
    }

    /// The showing tab side by side with the tab viewed last before it, or the split ends.
    fn set_split(&mut self, on: bool) {
        let Some(active) = self.active_view() else {
            return;
        };
        if !on {
            if let Some((left, right)) = self.split.take() {
                let other = if left == active { right } else { left };
                self.engine.set_visible(other, false);
                self.history.shown(other.0, false, now());
                self.place_all();
                // As any tab switch: the showing tab has the keyboard.
                self.engine.focus(active);
            }
            return;
        }
        let others = self.tabs.iter().filter(|t| t.view != active);
        let Some(last) = others.max_by_key(|t| t.viewed).map(|t| t.view) else {
            return;
        };
        if let Some((left, right)) = self.split {
            let other = if left == active { right } else { left };
            self.engine.set_visible(other, false);
        }
        self.split = Some((active, last));
        self.place_all();
        self.engine.set_visible(last, true);
        self.history.shown(last.0, true, now());
    }

    fn show(&mut self, tab: ViewId) {
        if let Some(lazy) = self.tab_mut(tab).filter(|t| t.lazy) {
            lazy.lazy = false;
            let url = lazy.url.clone();
            self.engine.navigate(tab, &url);
        }
        self.engine.set_visible(tab, true);
        self.engine.focus(tab);
        self.history.shown(tab.0, true, now());
        self.nudge(tab);
    }

    fn run(&mut self, command: Command, from: ViewId) {
        match command {
            Command::NewTab => return self.new_tab(),
            Command::NewWindow => return self.new_window(),
            Command::NewBurnerTab => return self.new_burner_tab(),
            Command::ReopenClosed => return self.reopen_closed(),
            Command::Downloads => return self.open_downloads(),
            Command::Space(at) => {
                if let Some(id) = self.spaces.get(at).map(|s| s.id) {
                    self.switch_space(id);
                }
                return;
            }
            Command::ToggleSidebar => {
                self.sidebar_hidden = !self.sidebar_hidden;
                return self.store.set(SIDEBAR_HIDDEN, &self.sidebar_hidden);
            }
            _ => {}
        }
        let Some(active) = self.active_view() else {
            return;
        };
        let count = self.tabs.len();
        match command {
            Command::NextTab => self.select((self.active + 1) % count),
            Command::PreviousTab => self.select((self.active + count - 1) % count),
            Command::SelectTab(index) => self.select(index),
            Command::LastTab => self.select(count - 1),
            Command::CloseTab => self.engine.close_view(active),
            Command::FocusAddress => self.focus_address(),
            Command::SwitchFocus if Some(from) == self.shell => self.engine.focus(active),
            Command::SwitchFocus => self.focus_address(),
            Command::Page(command) => {
                // The find bar and print preview take the keyboard, which may be in the shell.
                if matches!(command, PageCommand::Find | PageCommand::Print) {
                    self.engine.focus(active);
                }
                self.engine.page_command(active, command);
            }
            Command::ToggleFullscreen => self.toggle_fullscreen(),
            Command::Bookmark => self.toggle_bookmark(),
            Command::Scrub => {
                let site = self
                    .tabs
                    .get(self.active)
                    .and_then(|t| renegade_shield::site(&t.url));
                if let Some(site) = site {
                    let what = self.scrub_rules.button(&site);
                    self.scrub(active, what, false, false);
                }
            }
            Command::PersonaSwitcher => self.dispatch(json!({ "type": "press", "id": "persona" })),
            Command::MoveTab(step) => self.step_tab(self.active, step),
            Command::Nav(nav) => self.nav_active(nav),
            Command::Duplicate => {
                let tab = &self.tabs[self.active];
                let (url, persona) = (tab.url.clone(), tab.persona.clone());
                self.open_from(active, url, persona, false);
            }
            Command::NewTab
            | Command::NewWindow
            | Command::NewBurnerTab
            | Command::ReopenClosed
            | Command::Downloads
            | Command::Space(_)
            | Command::ToggleSidebar => {}
        }
    }

    /// Back, forward, reload or stop in the showing tab, which gets the keyboard (a click on a
    /// button gave it to the shell).
    fn nav_active(&mut self, nav: Nav) {
        let Some(active) = self.active_view() else {
            return;
        };
        if nav == Nav::Reload && !self.history_off && !self.in_burner(active) {
            let tab = &self.tabs[self.active];
            let (url, persona) = (tab.url.clone(), tab.persona.clone());
            let site = renegade_shield::site(&url);
            let (kind, at) = (Kind::Reload, now());
            let history = &mut self.history;
            let site = site.as_deref();
            history.navigated(active.0, &url, &persona, site, kind, true, at);
        }
        self.user_navigates(active);
        self.engine.nav(active, nav);
        self.engine.focus(active);
    }

    fn set_fullscreen(&self, on: bool) {
        if let Some(shell) = self.shell {
            self.engine.set_fullscreen(shell, on);
        }
    }

    /// F11. In page full screen it ends that, and the window goes back as it was.
    fn toggle_fullscreen(&mut self) {
        if let Some(view) = self.page_fullscreen {
            self.window_fullscreen = false;
            self.engine.exit_page_fullscreen(view);
            return;
        }
        self.window_fullscreen = !self.window_fullscreen;
        self.set_fullscreen(self.window_fullscreen);
    }

    fn leave_fullscreen(&mut self) {
        self.window_fullscreen = false;
        if self.page_fullscreen.is_none() {
            self.set_fullscreen(false);
        }
    }

    /// A page entered or left full screen: the window follows, unless F11 holds it there.
    fn page_fullscreen_changed(&mut self, view: ViewId, fullscreen: bool) {
        if fullscreen {
            if self.tab_mut(view).is_none() {
                return;
            }
            if self.page_fullscreen.is_none() && !self.window_fullscreen {
                self.set_fullscreen(true);
            }
            self.page_fullscreen = Some(view);
        } else if self.page_fullscreen == Some(view) {
            self.page_fullscreen = None;
            if !self.window_fullscreen {
                self.set_fullscreen(false);
            }
        }
    }

    fn focus_address(&self) {
        if let Some(shell) = self.shell {
            self.engine.focus(shell);
            self.dispatch(json!({ "type": "focusAddress" }));
        }
    }

    /// The engine closed `view`. If it was showing, its right-hand neighbour shows instead (the
    /// left one when it was last). Once no tab is left the engine closes the window.
    fn closed(&mut self, view: ViewId) {
        let Some(index) = self.tabs.iter().position(|t| t.view == view) else {
            return;
        };
        // Its site's rules for closing, once the tab is gone.
        let ending =
            (self.scrub_target(view, false)).filter(|_| !self.in_burner(view) && !self.closing);
        let persona = self.tabs[index].persona.clone();
        let ending = ending.map(|(_, site, origins)| (persona, site, origins));
        self.cache_off.remove(&view);
        self.reforged.retain(|r| r.0 != view);
        self.following.remove(&view);
        self.history.closed(view.0, now());
        self.logins.closed(view);
        self.translations.remove(&view);
        self.translating.remove(&view);
        self.page_fullscreen_changed(view, false);
        // A tab moving to another persona: its replacement takes its place, and shows if it did.
        if let Some(next) = self.tabs[index].moving_to.take().filter(|_| !self.closing) {
            let old = std::mem::replace(&mut self.tabs[index], *next);
            let new = &mut self.tabs[index];
            (new.parent, new.pinned, new.trail) = (old.parent, old.pinned, old.trail);
            new.group = old.group;
            new.muted = old.muted;
            let new = new.view;
            if old.muted {
                self.engine.page_command(new, PageCommand::Mute);
            }
            self.reparent(view, Some(new), None);
            if let Some((left, right)) = self.split {
                let swap = |v: ViewId| if v == view { new } else { v };
                self.split = Some((swap(left), swap(right)));
                self.place_all();
            }
            if index == self.active {
                self.show(new);
            }
            self.forget_spent_burners();
            if let Some((persona, site, origins)) = ending {
                self.site_tab_closed(&persona, &site, origins);
            }
            return;
        }
        self.shelve(index);
        if let Some((left, right)) = self.split.filter(|(l, r)| *l == view || *r == view) {
            self.split = None;
            let other = if left == view { right } else { left };
            self.engine.set_bounds(other, self.content);
        }
        // Its children take its place in the tree; the first of a root's starts its trail.
        let gone = self.tabs.remove(index);
        self.reparent(view, gone.parent, gone.trail);
        // The engine closes a window with its last tab: Upkeep's hidden view must not keep it.
        if self.tabs.is_empty() {
            self.end_check();
        }
        self.forget_spent_burners();
        if let Some((persona, site, origins)) = ending {
            self.site_tab_closed(&persona, &site, origins);
        }
        self.show_after_removed(index);
    }

    /// Tab `index` has left the list: if it showed, its right-hand neighbour shows instead (the
    /// left one when it was last).
    fn show_after_removed(&mut self, index: usize) {
        if self.tabs.is_empty() {
            self.active = 0;
        } else if index < self.active {
            self.active -= 1;
        } else if index == self.active {
            self.active = index.min(self.tabs.len() - 1);
            self.show(self.tabs[self.active].view);
        }
    }

    /// Takes tab `index` out of this window, for another (D140): out of its trail (its children
    /// take its place), its group, its split and its full screen, as when it closes; it is not
    /// shelved.
    fn detach(&mut self, index: usize) -> Tab {
        let view = self.tabs[index].view;
        if self.page_fullscreen == Some(view) {
            self.engine.exit_page_fullscreen(view);
            self.page_fullscreen_changed(view, false);
        }
        if let Some((left, right)) = self.split.filter(|(l, r)| *l == view || *r == view) {
            self.split = None;
            let other = if left == view { right } else { left };
            self.engine.set_bounds(other, self.content);
        }
        self.hide_list();
        let mut tab = self.tabs.remove(index);
        self.reparent(view, tab.parent, tab.trail.take());
        (tab.parent, tab.group) = (None, None);
        self.show_after_removed(index);
        tab
    }

    /// The shell's commands. Bodies come from our own page, but are still checked: a missing
    /// or odd field does nothing.
    fn rpc(&mut self, command: &str, body: &Value) -> Value {
        if let Some(reply) = self.site_card_rpc(command, body) {
            return reply;
        }
        if let Some(reply) = self.panel_rpc(command, body) {
            return reply;
        }
        if let Some(reply) = self.space_rpc(command, body) {
            return reply;
        }
        if let Some(reply) = self.nudge_rpc(command, body) {
            return reply;
        }
        let tab_index = || {
            let id = body["id"].as_u64()?;
            self.tabs.iter().position(|t| t.view == ViewId(id))
        };
        match command {
            "ready" => {
                self.shell_ready = true;
                let state = self.state_json();
                self.pushed = state.to_string();
                return state;
            }
            // The shell's own visibility: false while the window is minimized or covered whole.
            "shown" => {
                if let Some(shell) = self.shell {
                    let shown = body["shown"].as_bool().unwrap_or(true);
                    self.engine.set_window_shown(shell, shown);
                }
            }
            "layout" => {
                let field = |name: &str| {
                    body[name]
                        .as_i64()
                        .and_then(|v| i32::try_from(v.max(0)).ok())
                        .unwrap_or(0)
                };
                self.content = Rect {
                    x: field("x"),
                    y: field("y"),
                    width: field("width"),
                    height: field("height"),
                };
                self.place_all();
                if let Some(peek) = &self.peek {
                    self.engine.set_bounds(peek.tab.view, self.peek_bounds());
                }
            }
            "select" => {
                if let Some(index) = tab_index() {
                    self.select(index);
                }
            }
            "close" => {
                if let Some(index) = tab_index() {
                    self.engine.close_view(self.tabs[index].view);
                }
            }
            "newTab" => self.new_tab(),
            "newWindow" => self.new_window(),
            // This window's tabs along the top or down the side, and its sidebar's width (D165).
            "setWindowStrip" => match body["on"].as_bool() {
                Some(on) => self.strip = on,
                None => return json!({ "error": "on must be true or false" }),
            },
            "sidebarWidth" => {
                self.sidebar_width = (body["width"].as_i64())
                    .map(|w| w.clamp(SIDEBAR_WIDTH.0.into(), SIDEBAR_WIDTH.1.into()) as i32);
            }
            // The window's own buttons, in the shell's title bar (D160).
            "windowButton" => {
                let button = match body["button"].as_str() {
                    Some("minimize") => WindowButton::Minimize,
                    Some("maximize") => WindowButton::Maximize,
                    Some("close") => WindowButton::Close,
                    _ => return json!({ "error": "no such button" }),
                };
                if let Some(shell) = self.shell {
                    self.engine.window_button(shell, button);
                }
            }
            // The tab's menu: "Move tab to new window" (no `window`), "Move tab to window ›".
            "moveToWindow" => {
                if let Some(index) = tab_index() {
                    let to = body["window"].as_u64().map(ViewId);
                    self.move_to_window(index, to);
                }
            }
            // A tab dragged out of the window and dropped at a point on the screen (D143).
            "dropOutside" => {
                let at = |key: &str| body[key].as_i64().and_then(|v| i32::try_from(v).ok());
                if let (Some(index), Some(x), Some(y)) = (tab_index(), at("x"), at("y")) {
                    self.drop_outside(index, x, y);
                }
            }
            // The showing tab's login offer: save (or update), never for this site, dismiss.
            // Triage (docs/specs/tabs-and-omnibox.md, Triage): a proposal applied, the last one
            // taken back, the sheet put away.
            "triage" => {
                let key = body["key"].as_str().unwrap_or_default();
                let proposal = self.proposals().into_iter().find(|p| p.key() == key);
                match proposal {
                    Some(proposal) => self.apply(proposal),
                    None => return json!({ "error": "no such proposal now" }),
                }
            }
            "triageUndo" => self.undo_triage(),
            // The answer to a hint (D106): Enable opens Settings › AI; Don't show again keeps
            // that in the AI's setup. To Forge's offer (D107): Fix starts Forge on the showing
            // tab, the offer's; to Reforge's (D109), Rebuild rebuilds it. Either way the line
            // goes.
            "hint" => {
                let Some(id) = self.hints.answered() else {
                    return json!({ "error": "no hint" });
                };
                match body["answer"].as_str() {
                    Some("fix") => return self.start_forge(),
                    Some("rebuild") => return self.start_reforge(),
                    Some("never") => self.ai.dismiss_hint(id, &self.store),
                    Some("enable") => {
                        self.rpc("openSettings", &json!({ "section": "s-ai" }));
                    }
                    _ => {}
                }
            }
            // Forge: the AI writes a fix for the showing tab's site.
            "forge" => return self.start_forge(),
            // Reforge: the showing page rebuilt without the site's clutter.
            "reforge" => return self.start_reforge(),
            // The star next to the address bar: Ctrl+D.
            "bookmark" => self.toggle_bookmark(),
            "triageClose" => {
                self.triage_asked = false;
                self.triage_undo = None;
                let shown = self
                    .proposals()
                    .iter()
                    .map(triage::Proposal::key)
                    .collect::<Vec<_>>();
                self.triage_dismissed.extend(shown);
            }
            // Sessions: a trail saved and closed; one reopened; one deleted.
            "saveTrail" => {
                if let Some(index) = tab_index() {
                    self.save_trail(index);
                }
            }
            // A selection's or a group's tabs saved and closed; the window's saved (D137).
            "saveTabs" => {
                let views: Vec<ViewId> = (body["ids"].as_array().into_iter().flatten())
                    .filter_map(Value::as_u64)
                    .map(ViewId)
                    .collect();
                let members: Vec<usize> = (0..self.tabs.len())
                    .filter(|&i| views.contains(&self.tabs[i].view))
                    .collect();
                let Some(&first) = members.first() else {
                    return json!({ "error": "no tab to save" });
                };
                let named = body["group"]
                    .as_u64()
                    .and_then(|g| self.groups.iter().find(|x| x.id == g));
                let name = match named {
                    Some(group) => group.name.clone(),
                    None => self.trail_name(self.root(first)),
                };
                self.save_tabs(&members, name, true);
            }
            "saveWindow" => self.save_window(),
            "resumeSession" => {
                if let Some(id) = body["id"].as_i64() {
                    self.resume(id);
                }
            }
            "deleteSession" => {
                if let Some(id) = body["id"].as_i64() {
                    self.sessions.retain(|s| s.id != id);
                    self.store.delete_named_session(id);
                }
            }
            // The peek's pane: a tab of its own, or closed.
            "peek" => self.close_peek(body["keep"] == true),
            // The answer to a duplicate's offer: that tab, or another one after all.
            "duplicate" => {
                if let Some(d) = self.duplicate.take() {
                    match body["choice"].as_str() {
                        Some("switch") => {
                            if let Some(i) = self.tabs.iter().position(|t| t.view == d.existing) {
                                self.select(i);
                            }
                        }
                        Some("open") => self.open_from(d.opener, d.url, d.persona, d.background),
                        _ => {}
                    }
                }
            }
            // The offer to translate the showing tab's page, and its translation (D177).
            "translate" => {
                if let Some(error) = self.translate_rpc(body) {
                    return json!({ "error": error });
                }
            }
            // The shell's translator worker's answer (D177).
            "translated" => self.translated_rpc(body),
            "login" => {
                if let Some(view) = self.active_view() {
                    let choice = body["choice"].as_str().unwrap_or_default();
                    self.logins.answer(view, choice, &self.store);
                    self.name_from_vault();
                }
            }
            // The tree (docs/specs/tabs-and-omnibox.md, Structure: trails).
            "pin" => match (tab_index(), body["pinned"].as_bool()) {
                (Some(index), Some(pinned)) => self.pin(index, pinned),
                _ => return json!({ "error": "id and pinned are needed" }),
            },
            // The tab menu's Mute tab and Unmute tab (D164).
            "mute" => match (tab_index(), body["muted"].as_bool()) {
                (Some(index), Some(muted)) => {
                    self.tabs[index].muted = muted;
                    let command = if muted {
                        PageCommand::Mute
                    } else {
                        PageCommand::Unmute
                    };
                    self.engine.page_command(self.tabs[index].view, command);
                }
                _ => return json!({ "error": "id and muted are needed" }),
            },
            // A drag in the sidebar or the strip; the steps of the tab's menu.
            "moveTab" => match (tab_index(), To::from_json(body)) {
                (Some(index), Some(to)) => {
                    let view = self.tabs[index].view;
                    if !self.place_tab(view, to) {
                        return json!({ "error": "cannot move there" });
                    }
                }
                _ => return json!({ "error": "id and a place are needed" }),
            },
            "stepTab" => match (tab_index(), Step::from_json(body)) {
                (Some(index), Some(step)) => self.step_tab(index, step),
                _ => return json!({ "error": "id and step are needed" }),
            },
            "renameTrail" => {
                let name: String = body["name"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(80)
                    .collect();
                let Some(index) = tab_index() else {
                    return json!({ "error": "unknown tab" });
                };
                let root = self.root(index);
                self.tabs[root].trail = (!name.is_empty()).then_some(name);
            }
            // Manual groups (D136): the selection grouped, a group renamed, coloured, undone.
            "groupTabs" => {
                let views: Vec<ViewId> = (body["ids"].as_array().into_iter().flatten())
                    .filter_map(Value::as_u64)
                    .map(ViewId)
                    .collect();
                if self.group_tabs(&views, None).is_none() {
                    return json!({ "error": "no tab to group" });
                }
            }
            "editGroup" => {
                let id = body["group"].as_u64();
                let Some(group) = self.groups.iter_mut().find(|g| Some(g.id) == id) else {
                    return json!({ "error": "unknown group" });
                };
                if let Some(name) = body["name"].as_str().map(tab_groups::clean_name) {
                    group.name = name;
                }
                if let Some(colour) = body["colour"].as_str().and_then(tab_groups::colour) {
                    group.colour = colour;
                }
                if let Some(folded) = body["folded"].as_bool() {
                    group.folded = folded;
                }
            }
            "ungroup" => {
                if let Some(id) = body["group"].as_u64() {
                    self.ungroup(id);
                }
            }
            // The address bar's list (docs/specs/tabs-and-omnibox.md, The list).
            "suggest" => {
                let text = body["text"].as_str().unwrap_or_default();
                return self.suggest(text, &body["anchor"]);
            }
            "listSelect" => {
                let count = self.omnibox.items.len();
                let index = body["index"].as_u64().and_then(|i| usize::try_from(i).ok());
                self.omnibox.selected = index.filter(|&i| i < count);
                let selected = self.omnibox.selected;
                self.dispatch_list(&json!({ "type": "selected", "selected": selected }));
                // The list's window never has the keyboard: the shell says the chosen row (D113).
                let row = selected.map(|i| self.omnibox.rows()["rows"][i].clone());
                return json!({ "row": row });
            }
            "listHide" => self.hide_list(),
            "unshelve" => {
                if let Some(id) = body["id"].as_i64() {
                    self.unshelve(id);
                }
            }
            "reopenWindow" => {
                if let Some(at) = body["closedAt"].as_i64() {
                    self.reopen_window(at);
                }
            }
            // Shift+Delete on the row the arrow keys chose: that place leaves the history for good.
            // The rows for what is typed come back without it.
            "listRemove" => {
                if let Some(destination) = self.listed_destination(&body["index"]) {
                    self.history.forget(destination);
                }
                return self.relist();
            }
            // From the list's own page: a row's "Never suggest this site".
            "listNever" => {
                if let Some(destination) = self.listed_destination(&body["index"]) {
                    let site = self.history.destinations()[destination].site.clone();
                    self.history.never_suggest(&site, true);
                    self.save_never_suggested();
                }
                let rows = self.relist();
                let count = rows["rows"].as_array().map_or(0, Vec::len);
                self.dispatch(json!({ "type": "listRows", "count": count }));
            }
            // From the list's own page: its rows once it has loaded, and the row clicked.
            "listReady" => {
                return (self.logins.list_rows()).unwrap_or_else(|| self.omnibox.rows());
            }
            "listPick" | "listOpen" => {
                let index = body["index"].as_u64().and_then(|i| usize::try_from(i).ok());
                match (index, self.logins.listing().is_some()) {
                    (Some(index), true) => self.vault_pick(index, command == "listOpen"),
                    (Some(index), false) => self.pick(index),
                    (None, _) => {}
                }
            }
            // "Sign in as" the showing tab's persona's login (the vault, M5).
            "signInAs" => {
                let page = self.tabs.get(self.active).map(|t| (t.view, t.url.clone()));
                if let Some((view, page)) = page
                    && let Some(script) = self.logins.sign_in_as(view, &page)
                {
                    self.engine.run_script(view, &script);
                    self.name_from_vault();
                }
            }
            // Enter: the row the arrow keys chose (or row one, completed inline), else what was
            // typed, as an address or a search.
            "go" => {
                let row = body["row"].as_u64().and_then(|r| usize::try_from(r).ok());
                if let Some(row) = row.filter(|&r| r < self.omnibox.items.len()) {
                    self.pick(row);
                    return json!({ "ok": true });
                }
                self.hide_list();
                let search = self.engines.template(&self.search_engine);
                let url = body["text"]
                    .as_str()
                    .and_then(|text| address::resolve(text, search));
                if let (Some(url), Some(active)) = (url, self.active_view()) {
                    if let Some(tab) = self.tab_mut(active) {
                        tab.next_kind = Some(Kind::Chosen);
                    }
                    self.user_navigates(active);
                    self.engine.navigate(active, &url);
                    self.engine.focus(active);
                }
            }
            "back" | "forward" | "reload" | "stop" => {
                let nav = match command {
                    "back" => Nav::Back,
                    "forward" => Nav::Forward,
                    "reload" => Nav::Reload,
                    _ => Nav::Stop,
                };
                self.nav_active(nav);
            }
            // The address bar was clicked: the keyboard follows. Asked by the page after the
            // click, so the click itself is never disturbed.
            "focusShell" => {
                if let Some(shell) = self.shell {
                    self.engine.focus(shell);
                }
            }
            // Truth mode on the showing tab's site, for its persona: a scope, or `null` (off). The
            // page reloads past the cache with the device it is now told about.
            "truth" => {
                let scope = body["scope"]
                    .as_str()
                    .filter(|s| crate::identity::SCOPES.contains(s));
                let Some((view, persona, site)) = self.tabs.get(self.active).and_then(|tab| {
                    Some((
                        tab.view,
                        tab.persona.clone(),
                        renegade_shield::site(&tab.url)?,
                    ))
                }) else {
                    return json!({ "error": "not a web page" });
                };
                log::info!("truth mode {}", scope.unwrap_or("off"));
                self.set_truth(persona, site, scope);
                self.engine.nav(view, Nav::ReloadFresh);
                self.engine.focus(view);
            }
            // The answer to the showing tab's location question: the persona's place (`place`,
            // the default), the real location (`real`: truth mode for the location on the site,
            // kept like any truth mode), or none (`block`).
            "answerLocation" => {
                let Some(tab) = self.tabs.get_mut(self.active) else {
                    return json!({ "error": "no tab" });
                };
                let Some((id, _)) = tab.asked.take() else {
                    return json!({ "error": "no question" });
                };
                let (persona, site) = (tab.persona.clone(), renegade_shield::site(&tab.url));
                let answer = match body["answer"].as_str() {
                    Some("place") => Answer::Allow,
                    Some("real") => {
                        if let Some(site) = site {
                            let key = (persona.clone(), site.clone());
                            let scope = match self.truth.get(&key).map(String::as_str) {
                                Some("hardware" | "everything") => "everything",
                                _ => "location",
                            };
                            self.set_truth(persona, site, Some(scope));
                        }
                        Answer::Allow
                    }
                    Some("block") => Answer::Deny,
                    _ => Answer::Dismiss,
                };
                log::info!("location question answered: {answer:?}");
                self.engine.answer_permission(id, answer);
                self.changed();
            }
            // The persona switcher: the showing tab moves to another persona, or (`newTab`) its
            // page opens as that persona in a new tab.
            "persona" => {
                let Some(persona) = body["persona"]
                    .as_str()
                    .filter(|id| self.personas.iter().any(|p| p.id == *id))
                    .map(str::to_owned)
                else {
                    return json!({ "error": "no such persona" });
                };
                if body["newTab"].as_bool() == Some(true) {
                    let url = self.tabs.get(self.active).map(|t| t.url.clone());
                    self.add_titled_tab(url.unwrap_or_default(), String::new(), persona);
                    self.select(self.tabs.len() - 1);
                } else {
                    self.move_tab(self.active, persona);
                }
            }
            // "Sign in with another account": a new persona, and the showing tab moves to it,
            // signed out.
            // "Sign in with another account" and "Open in a burner" (in memory, forgotten with its
            // last tab): a new persona, and the showing tab moves to it, signed out; or
            // (`newTab`) its page opens as that persona in a new tab.
            "newPersona" => {
                let burner = body["burner"].as_bool() == Some(true);
                let Some(persona) = self.new_persona(burner) else {
                    return json!({ "error": "no persona could be made" });
                };
                if !burner {
                    self.name_after_account.insert(persona.clone());
                }
                if body["newTab"].as_bool() == Some(true) {
                    let url = self.tabs.get(self.active).map(|t| t.url.clone());
                    self.add_titled_tab(url.unwrap_or_default(), String::new(), persona);
                    self.select(self.tabs.len() - 1);
                } else {
                    self.move_tab(self.active, persona);
                }
            }
            // Settings, at a `section` (an element's id, as its `#hash`) if one is given.
            "openSettings" => {
                let open = self
                    .tabs
                    .iter()
                    .position(|t| pages::is_page(&t.url, "settings"));
                let section = body["section"].as_str().filter(|s| {
                    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                });
                let url = section.map(|s| format!("{}#{s}", pages::SETTINGS_URL));
                match open {
                    Some(index) => {
                        self.select(index);
                        if let Some(url) = url {
                            self.engine.navigate(self.tabs[index].view, &url);
                        }
                    }
                    None => {
                        self.add_tab(url.unwrap_or_else(|| pages::SETTINGS_URL.into()));
                        self.select(self.tabs.len() - 1);
                    }
                }
            }
            "focusPage" => {
                if let Some(active) = self.active_view() {
                    self.engine.focus(active);
                }
            }
            // The Shield panel: pause Shield on the showing page (`scope: "page"`, until Renegade
            // closes) or on its site, or resume it. The page loads again under the new choice.
            "pauseShield" => {
                let tab = self.tabs.get(self.active);
                let site = tab.and_then(|tab| renegade_shield::site(&tab.url));
                let (Some(tab), Some(site), Some(paused)) = (tab, site, body["paused"].as_bool())
                else {
                    return json!({ "error": "not a web page" });
                };
                let page = body["scope"] == "page";
                log::info!(
                    "Shield {} on a {}",
                    if paused { "paused" } else { "resumed" },
                    if page { "page" } else { "site" }
                );
                match page {
                    true => self.lists.shield.set_page_paused(&tab.url, paused),
                    false => self.lists.pause(&self.store, &site, paused),
                }
                // Every renderer hears it before the reload: the page's scriptlets go with it.
                self.engine.set_page_state(&self.page_state());
                // Past the cache: a script or an ad the page had while paused would come from
                // there without asking Shield.
                self.engine.nav(tab.view, Nav::ReloadFresh);
                // Like the other buttons: the click gave the shell the keyboard.
                self.engine.focus(tab.view);
            }
            // "Report this page": kept on this computer, with the page's HTML once it comes.
            "report" => {
                let kind = body["kind"]
                    .as_str()
                    .filter(|k| matches!(*k, "ad" | "broken"));
                let note: String = body["note"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(report::NOTE_MAX)
                    .collect();
                let tab = self.tabs.get(self.active);
                let site = tab.and_then(|tab| renegade_shield::site(&tab.url));
                let (Some(kind), Some(tab), Some(site)) = (kind, tab, site) else {
                    return json!({ "error": "not a web page" });
                };
                let saved = report::save(
                    &self.reports,
                    &report::Report {
                        kind,
                        note: &note,
                        url: &tab.url,
                        title: &tab.title,
                        site: &site,
                        paused: self.lists.shield.is_paused(&site),
                        lists: self.lists.enabled(),
                        requests: &tab.requests,
                        not_kept: tab.not_kept,
                        page_paused: self.lists.shield.is_page_paused(&tab.url),
                        hidden: tab.hidden_rules(),
                        frames_stopped: tab.stopped_frames(),
                        consent: tab.consents(),
                    },
                );
                return match saved {
                    Ok(folder) => {
                        log::info!("page report saved");
                        let shown = folder.display().to_string();
                        let (view, url) = (tab.view, tab.url.clone());
                        let id = self.engine.page_source(view);
                        self.reporting.insert(id, folder);
                        if kind == "ad" {
                            self.hint("ads", view, &url);
                        }
                        json!({ "ok": true, "folder": shown })
                    }
                    Err(e) => {
                        log::warn!("page report not saved: {e}");
                        json!({ "error": format!("not saved: {e}") })
                    }
                };
            }
            // Scrub (docs/specs/site-data-and-vault.md): a preset (`devRefresh` by the button) or
            // the options' boxes, for the showing page's site or its exact origin.
            "scrub" => {
                let site = (self.tabs.get(self.active)).and_then(|t| renegade_shield::site(&t.url));
                let what = match body["preset"].as_str() {
                    // The button: the site's own default preset, else Dev refresh.
                    Some("button") => site.map(|site| self.scrub_rules.button(&site)),
                    Some(name) => self.scrub_rules.preset(name),
                    None => Some(scrub::What::from_json(&body["what"])),
                };
                let exact = body["scope"] == "origin";
                let all = body["where"] == "all";
                let view = self.tabs.get(self.active).map(|t| t.view);
                return match (what, view) {
                    (Some(what), Some(view)) => self.scrub(view, what, exact, all),
                    (None, _) => json!({ "error": "unknown preset" }),
                    (_, None) => json!({ "error": "not a web page" }),
                };
            }
            // The Scrub panel: the showing page's site and origins; their storage's size comes
            // as `scrubSizes`.
            "scrubPanel" => return self.scrub_panel(),
            // The site's rules, and the presets saved (Scrub, part two).
            "scrubRule" => {
                let Some(site) = body["site"].as_str() else {
                    return json!({ "error": "no site" });
                };
                let name = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                let rule = &body["rule"];
                let rule = scrub::Rule {
                    default: name(&rule["default"]),
                    on_close: name(&rule["onClose"]),
                    never_cache: rule["neverCache"].as_bool().unwrap_or(false),
                    keep_nothing: rule["keepNothing"].as_bool().unwrap_or(false),
                };
                self.scrub_rules.set_rule(site, rule);
                self.save_scrub_rules();
                let views: Vec<ViewId> = self.tabs.iter().map(|t| t.view).collect();
                for view in views {
                    self.never_cache(view);
                }
            }
            "savePreset" => {
                let name = body["name"].as_str().unwrap_or_default().trim().to_owned();
                if name.is_empty() || scrub::preset(&name).is_some() || name == "button" {
                    return json!({ "error": "that name is taken" });
                }
                let what = scrub::What::from_json(&body["what"]);
                let presets = &mut self.scrub_rules.presets;
                match presets.iter_mut().find(|(n, _)| *n == name) {
                    Some(saved) => saved.1 = what,
                    None => presets.push((name, what)),
                }
                self.save_scrub_rules();
            }
            "deletePreset" => {
                let name = body["name"].as_str().unwrap_or_default();
                self.scrub_rules.presets.retain(|(n, _)| n != name);
                self.save_scrub_rules();
            }
            // The Shield panel's lists, for the showing page.
            "shieldPanel" => {
                return match self.tabs.get(self.active) {
                    Some(tab) => panel(tab),
                    None => json!({ "error": "no tab" }),
                };
            }
            // The tray's buttons (M9): a popup in the showing tab's persona, never a burner's.
            "extensionPopup" => {
                let id = body["id"].as_str().unwrap_or_default();
                let burner = self.active_view().is_none_or(|v| self.in_burner(v));
                if let (None, Some(view), false) =
                    (self.extensions.popup(id), self.active_view(), burner)
                {
                    self.extensions.click(&self.engine, view, id);
                } else if let (Some(url), false) = (self.extensions.popup(id), burner) {
                    let field = |name: &str| body[name].as_f64().map_or(0, |v| v.round() as i32);
                    let anchor = Rect {
                        x: field("x"),
                        y: field("y"),
                        width: field("width"),
                        height: field("height"),
                    };
                    let persona = self.current_persona();
                    let window = self.shell.unwrap_or_default();
                    self.engine
                        .open_extension_popup(window, &persona, &url, anchor);
                }
            }
            // A store listing's Add to Renegade: Settings › Extensions asks, as for any listing.
            "addToRenegade" => {
                let listing = self.tabs.get(self.active);
                let listing = listing.and_then(|t| crate::extensions::store_listing(&t.url));
                if let Some(id) = listing {
                    self.open_settings_at(&format!("add={id}"));
                }
            }
            "pinExtension" => {
                let id = body["id"].as_str().unwrap_or_default();
                let pinned = body["pinned"].as_bool().unwrap_or(false);
                self.extensions.pin(id, pinned, &self.store);
            }
            "zoomReset" => {
                if let Some(active) = self.active_view() {
                    self.engine.page_command(active, PageCommand::ZoomReset);
                }
            }
            // The toolbar's downloads button (D172).
            "openDownloads" => self.open_downloads(),
            _ => return json!({ "error": "unknown command" }),
        }
        json!({ "ok": true })
    }

    fn state_json(&self) -> Value {
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                json!({
                    "id": tab.view.0,
                    "title": tab.title,
                    "url": tab.url,
                    "loading": tab.loading,
                    "canGoBack": tab.can_go_back,
                    "canGoForward": tab.can_go_forward,
                    "active": i == self.active,
                    "zoom": tab.zoom,
                    "blocked": tab.blocked,
                    "hidden": tab.hidden_elements(),
                    "banner": tab.consent.values().next().map(|c| c.outcome.name()),
                    "persona": tab.persona,
                    "pinned": tab.pinned,
                    "muted": tab.muted,
                    // The site asking for the location, while it waits for an answer.
                    "asked": tab.asked.as_ref().map(|(_, origin)| {
                        renegade_shield::site(origin).unwrap_or_else(|| origin.clone())
                    }),
                    "stale": self.is_stale(i, now()),
                    "depth": self.ancestors(i).len(),
                    "parent": tab.parent.map(|p| p.0),
                    "root": self.tabs[self.root(i)].view.0,
                    "group": tab.group,
                    // Its site's icon, relative to the shell (D159), if one is kept.
                    "icon": self.favicons.path(&tab.url),
                    // The account its persona is signed in as on its site, when known.
                    "account": renegade_shield::site(&tab.url)
                        .and_then(|site| self.accounts.get(&(tab.persona.clone(), site))),
                })
            })
            .collect();
        // Each trail of more than one tab: its root, its name and its size.
        let mut sizes: HashMap<usize, usize> = HashMap::new();
        for i in (0..self.tabs.len()).filter(|&i| !self.tabs[i].pinned) {
            *sizes.entry(self.root(i)).or_default() += 1;
        }
        let mut trails: Vec<Value> = (sizes.into_iter())
            .filter(|&(_, size)| size > 1)
            .map(|(root, size)| {
                let id = self.tabs[root].view.0;
                json!({ "root": id, "name": self.trail_name(root), "size": size })
            })
            .collect();
        trails.sort_by_key(|t| t["root"].as_u64());
        // The manual groups, in the tabs' order, with their size.
        let groups: Vec<Value> = (self.groups.iter())
            .map(|g| {
                let first = self.tabs.iter().position(|t| t.group == Some(g.id));
                let size = self.tabs.iter().filter(|t| t.group == Some(g.id)).count();
                (
                    first,
                    json!({ "id": g.id, "name": g.name, "colour": g.colour, "size": size, "folded": g.folded }),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_values()
            .collect();
        // The Shield button, for the showing tab's site; none for a page that is not a web site.
        let shield = self
            .tabs
            .get(self.active)
            .and_then(|tab| Some((renegade_shield::site(&tab.url)?, &tab.url)))
            .map(|(site, url)| {
                json!({
                    "paused": self.lists.shield.is_paused(&site),
                    "pagePaused": self.lists.shield.is_page_paused(url),
                    "site": site,
                })
            });
        // Who each persona is: the label the user knows, and the character sites are told about.
        let personas: Vec<Value> = self
            .personas
            .iter()
            .map(|p| {
                json!({
                    "id": p.id,
                    "label": p.label,
                    "colour": p.colour,
                    "glyph": p.glyph,
                    "symbol": p.symbol,
                    "character": p.character.name,
                    "home": p.character.home.name,
                    "burner": p.burner,
                })
            })
            .collect();
        // For the switcher: who each persona is signed in as on the showing tab's site.
        let site = self
            .tabs
            .get(self.active)
            .and_then(|tab| renegade_shield::site(&tab.url));
        let accounts: serde_json::Map<String, Value> = self
            .accounts
            .iter()
            .filter(|((_, s), _)| Some(s) == site.as_ref())
            .map(|((persona, _), account)| (persona.clone(), json!(account)))
            .collect();
        // The shelf, newest first. ponytail: the newest 200; the address bar finds the rest.
        let shelf: Vec<Value> = (self.shelf.iter().rev().take(200))
            .map(|s| json!({ "id": s.item.id, "url": s.item.url, "title": s.item.title, "trail": s.item.trail }))
            .collect();
        let (sign_in_as, login_warning) = self.logins.shell_tab(self.active_view());
        json!({
            "type": "state",
            "strip": self.strip,
            "sidebarWidth": self.sidebar_width,
            "sidebarHidden": self.sidebar_hidden,
            "tabs": tabs,
            "windows": (self.other_windows().into_iter())
                .map(|(shell, tab)| {
                    let (title, url) = tab.map_or(("", ""), |t| (&t.title, &t.url));
                    json!({ "id": shell.0, "title": title, "url": url })
                })
                .collect::<Vec<_>>(),
            "trails": trails,
            "groups": groups,
            "shelf": shelf,
            "closedWindows": self.closed_windows_json(),
            "spaces": self.spaces_json(),
            "personas": personas,
            "accounts": accounts,
            // The toolbar's downloads button: what runs, or nothing before this run's first.
            "downloads": self.downloads.summary(),
            "fullscreen": self.window_fullscreen || self.page_fullscreen.is_some(),
            // The title bar's middle button: maximize, or restore (D160).
            "maximized": self.window.is_some_and(|b| b.maximized),
            "shield": shield,
            "identity": self.tabs.get(self.active).and_then(|tab| self.card(tab)),
            "login": self.logins.shell(self.active_view()),
            // The offer to translate the page, or where its translation is (D177).
            "translate": self.translate_shell(),
            "split": self.split.map(|(l, r)| [l.0, r.0]),
            // The pane open under its button (D146): its button says so.
            "panel": self.panel.pane(),
            "peek": self.peek.as_ref().map(|p| json!({ "url": p.tab.url })),
            "triage": self.triage_json(),
            // The AI's activity indicator: which feature, and where its data goes (rule 9).
            "aiWorking": self.ai.working(),
            // A hint at a moment the AI would have helped and is off (D106).
            "hint": self.hints.shell(self.active_view(), self.tabs.get(self.active).map_or("", |t| t.url.as_str())),
            // Forge, with AI on, never for a burner's tab (nothing of a burner reaches the disk
            // or a model); `to` says where the page goes (rule 9).
            "forge": ((self.ai.on() || self.can_rebuild()) && !self.active_view().is_some_and(|v| self.in_burner(v))).then(|| json!({
                "ai": self.ai.on(),
                "to": self.ai.destination(),
                "site": self.forge.as_ref().map(|f| &f.site),
                "status": self.forge.as_ref().map(|f| &f.status),
                "busy": self.forge.as_ref().is_some_and(|f| !f.done),
                // Reforge can rebuild the showing page: with AI, or an extractor for it (D96).
                "rebuild": self.can_rebuild(),
                // The site's AI fix stopped matching its pages (Upkeep, D98).
                "drifted": self.tabs.get(self.active).and_then(|t| renegade_shield::site(&t.url)).is_some_and(|s| self.recipes.is_drifted(&s)),
            })),
            "bookmarked": self.tabs.get(self.active).map(|t| self.bookmarks.iter().any(|b| b.url == t.url)),
            "sessions": self.sessions.iter().rev().map(|s| json!({ "id": s.id, "name": s.name, "count": s.tabs.len(), "summary": s.summary })).collect::<Vec<_>>(),
            "duplicate": self.duplicate.as_ref().map(|d| {
                let title = self.tabs.iter().find(|t| t.view == d.existing).map(|t| t.title.clone());
                json!({ "url": d.url, "title": title })
            }),
            "signInAs": sign_in_as,
            "loginWarning": login_warning,
            // Extensions never run in burners (S5): no tray there.
            "extensions": (!self.active_view().is_some_and(|v| self.in_burner(v))).then(|| self.extensions.tray()),
            "storeListing": self.tabs.get(self.active).is_some_and(|t| crate::extensions::store_listing(&t.url).is_some()),
        })
    }

    /// The page state every renderer is given: Shield's pauses, and the truth tags of the
    /// sites whose device is told as it is, which the engine's overrides function is given too.
    fn page_state(&self) -> String {
        let tags = |scoped: fn(&str) -> bool| -> Vec<String> {
            (self.truth.iter())
                .filter(|(_, scope)| scoped(scope))
                .filter_map(|((persona, site), _)| {
                    let persona = self.personas.iter().find(|p| p.id == *persona)?;
                    let told = renegade_personas::SiteIdentity::new(&persona.carried(), site)?;
                    Some(told.truth_tag())
                })
                .collect()
        };
        let hardware = tags(crate::identity::hardware);
        crate::identity::set_truth(hardware.clone(), tags(crate::identity::located));
        crate::identity::page_state(&self.lists.shield.page_state(), &hardware)
    }

    /// Bounce tracking (D49): tab `view` goes to `url`. A site it passed through, unused, is
    /// noted for clearing (and said in the ledger of the next page); then any of its persona's
    /// sites whose grace period is over are cleared, through this tab.
    fn browsing(&mut self, view: ViewId, url: &str, redirect: bool, gesture: bool) {
        let now = now();
        let site = renegade_shield::site(url);
        let origin = scrub::origin(url).unwrap_or_default();
        let Some(tab) = self.tab_mut(view) else {
            return;
        };
        let persona = tab.persona.clone();
        let Some((site, origin)) = tab.chain.browse(site, origin, redirect, gesture, now) else {
            return self.clear_bounces(view, &persona, now);
        };
        let key = (persona.clone(), site.clone());
        let exempt = self.accounts.contains_key(&key)
            || self.truth.contains_key(&key)
            || crate::bounce::signin_provider(&site);
        let mut row = (self.bounces.get(&key).cloned()).unwrap_or(renegade_store::Bounce {
            persona: persona.clone(),
            site: site.clone(),
            ..Default::default()
        });
        if !exempt && crate::bounce::counts(&row, now) {
            log::info!("bounce tracking: passed through a site");
            if let Some(tab) = self.tab_mut(view) {
                tab.carried.push(crate::bounce::ledger(&site));
            }
            row.bounced = now;
            row.origin = origin;
            self.save_bounce(row);
        }
        self.clear_bounces(view, &persona, now);
    }

    /// Tab `view` goes where the user sent it (the address bar, back and forward): for bounce
    /// tracking, as a click of theirs.
    fn user_navigates(&mut self, view: ViewId) {
        if let Some(tab) = self.tab_mut(view) {
            tab.chain.user();
        }
    }

    /// The user clicked or typed on tab `view`'s page at `url`: its site is used.
    fn touched(&mut self, view: ViewId, url: &str) {
        let Some(tab) = self.tab_mut(view) else {
            return;
        };
        tab.chain.touched();
        let persona = tab.persona.clone();
        let Some(site) = renegade_shield::site(url) else {
            return;
        };
        let key = (persona.clone(), site.clone());
        let mut row = (self.bounces.get(&key).cloned()).unwrap_or(renegade_store::Bounce {
            persona,
            site,
            ..Default::default()
        });
        // Once a minute is enough to know it was used.
        if now() - row.touched > 60_000 {
            row.touched = now();
            self.save_bounce(row);
        }
    }

    /// Keeps a bounce record, on disk unless its persona is a burner.
    fn save_bounce(&mut self, row: renegade_store::Bounce) {
        if !self
            .personas
            .iter()
            .any(|p| p.id == row.persona && p.burner)
        {
            self.store.save_bounce(row.clone());
        }
        self.bounces
            .insert((row.persona.clone(), row.site.clone()), row);
    }

    /// Clears the sites of `persona` passed through more than the grace period ago and not used
    /// since: their cookies, storage and service workers, through tab `view` (Scrub's commands).
    fn clear_bounces(&mut self, view: ViewId, persona: &str, now: i64) {
        let due: Vec<renegade_store::Bounce> = (self.bounces.values())
            .filter(|row| row.persona == persona && crate::bounce::due(row, now))
            .cloned()
            .collect();
        for mut row in due {
            let what = scrub::What {
                storage: true,
                service_workers: true,
                cookies: true,
                ..Default::default()
            };
            let origins = scrub::origins(&row.site, std::iter::once(row.origin.as_str()));
            for (method, params) in what.commands(&origins) {
                let id = self.engine.devtools(view, method, &params);
                let asked = match method {
                    scrub::LIST_COOKIES => Asked::BounceCookies(view, row.site.clone()),
                    _ => Asked::Bounced,
                };
                self.asked.insert(id, asked);
            }
            log::info!("bounce tracking: cleared a site passed through an hour ago");
            row.bounced = 0;
            self.save_bounce(row);
        }
    }

    /// Sets truth mode of `persona` on `site` (`None`: off), kept unless the persona is a burner,
    /// and tells the renderers and the engine.
    fn set_truth(&mut self, persona: String, site: String, scope: Option<&str>) {
        if !self.personas.iter().any(|p| p.id == persona && p.burner) {
            self.store.save_truth(&persona, &site, scope);
        }
        let key = (persona, site);
        match scope {
            Some(scope) => self.truth.insert(key, scope.to_owned()),
            None => self.truth.remove(&key),
        };
        self.engine.set_page_state(&self.page_state());
    }

    /// The identity card of `tab`'s persona on its site.
    fn card(&self, tab: &Tab) -> Option<Value> {
        let site = renegade_shield::site(&tab.url)?;
        let persona = self.personas.iter().find(|p| p.id == tab.persona)?;
        let truth = self.truth.get(&(tab.persona.clone(), site.clone()));
        let real = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        crate::identity::card(
            persona,
            &site,
            truth.map(String::as_str),
            crate::devices(),
            real,
        )
    }

    /// Links `theme.css` and `user.css` again in every page that has them: the shell, its list,
    /// the `renegade://` tabs.
    /// In every window: its shell, its list and its `renegade://` tabs.
    fn reload_styles(&mut self) {
        self.each_window(Self::reload_window_styles);
    }

    fn reload_window_styles(&mut self) {
        let pages = self
            .tabs
            .iter()
            .filter(|t| t.url.starts_with("renegade://"));
        let views = pages
            .map(|t| t.view)
            .chain(self.shell)
            .chain(self.omnibox.popup)
            .chain(self.panel.view);
        for view in views {
            self.engine.run_script(view, pages::STYLE_RELOAD);
        }
    }

    /// The commands of the settings and welcome pages (see [`from_own_page`]).
    fn settings_rpc(&mut self, command: &str, body: &Value) -> Value {
        // The vault's (M5): exports go to the user's Downloads folder, or else the profile's.
        let downloads = std::env::var_os("USERPROFILE").map_or_else(
            || self.reports.with_file_name("exports"),
            |home| PathBuf::from(home).join("Downloads"),
        );
        if let Some(reply) = self
            .ai
            .settings_rpc(command, body, &self.engine, &self.store)
        {
            return reply;
        }
        if let Some(reply) = self.translate_settings_rpc(command, body) {
            return reply;
        }
        if let Some(reply) = self.nudges_settings_rpc(command, body) {
            return reply;
        }
        // An extension's options page: a tab of the showing persona, never a burner's.
        if command == "openExtensionOptions" {
            let Some(url) = (self.extensions).options(body["id"].as_str().unwrap_or_default())
            else {
                return json!({ "error": "that extension has no options page running" });
            };
            let persona = self.current_persona();
            let persona = match self.personas.iter().any(|p| p.id == persona && p.burner) {
                true => self.first_persona(),
                false => persona,
            };
            let tab = self.make_tab(url, String::new(), persona);
            let end = self.tabs.len();
            self.insert_tab(end, tab);
            self.select(end);
            return json!({ "ok": true });
        }
        // A downloaded `.crx` (the downloads list's Open): checked from its file.
        if command == "checkExtension"
            && let Some(id) = body["download"].as_u64()
        {
            let download = i64::try_from(id).ok().and_then(|id| self.downloads.get(id));
            return match download.filter(|d| d.done()) {
                Some(d) => self.extensions.check_file(Path::new(&d.row.path)),
                None => json!({ "error": "that download is gone" }),
            };
        }
        if let Some(reply) =
            (self.extensions).settings_rpc(command, body, &self.engine, &self.store)
        {
            return reply;
        }
        if let Some(reply) = (self.updates).settings_rpc(command, body, &self.engine, &self.store) {
            return reply;
        }
        if let Some(reply) = self.logins.settings_rpc(command, body, &downloads) {
            for prefix in self.logins.breach_wanted() {
                let id = (self.engine).fetch(&format!("{}{prefix}", logins::BREACH_RANGE));
                self.logins.breach_asked(id, prefix);
            }
            return reply;
        }
        match command {
            "get" => {
                let engines: Vec<Value> = self
                    .engines
                    .engines
                    .iter()
                    .map(|engine| json!({ "id": engine.id, "name": engine.name }))
                    .collect();
                let current = if self.engines.contains(&self.search_engine) {
                    &self.search_engine
                } else {
                    &self.engines.default
                };
                json!({
                    // Settings › About: the version, and where the source is (the workspace's
                    // `repository`).
                    "version": env!("CARGO_PKG_VERSION"),
                    "repository": env!("CARGO_PKG_REPOSITORY"),
                    "engines": engines,
                    "searchEngine": current,
                    "default": self.engines.default,
                    "secureDns": self.secure_dns,
                    "suggestions": self.suggestions,
                    "strip": self.strip_default,
                    "theme": self.theme.name(),
                    "safeMode": self.safe_mode,
                    "defaultBrowser": default_browser(),
                    "staleDays": self.stale_days,
                    "shelveDays": self.shelve_days.map_or("off".into(), |d| d.to_string()),
                    "history": {
                        "never": self.history.never_suggested(),
                        "on": !self.history_off,
                        "days": self.history_days.map_or("forever".into(), |d| d.to_string()),
                    },
                    "sponsorblock": self.sponsor_mode.name(),
                    "identities": self.logins.identities(),
                    "breachCheck": self.logins.breach_on,
                    "generator": {
                        "length": self.logins.recipe.length,
                        "lower": self.logins.recipe.lower,
                        "upper": self.logins.recipe.upper,
                        "digits": self.logins.recipe.digits,
                        "symbols": self.logins.recipe.symbols,
                    },

                    "keepRunning": self.keep_running,
                    "lists": self.lists.json(),
                    "recipes": self.recipes.json(),
                    "packs": self.packs.as_ref().map(Packs::json),
                    "nudges": self.nudges.json(),
                    "translate": self.translate_settings(),
                })
            }
            "setPackUpdates" => match (body["on"].as_bool(), &mut self.packs) {
                (Some(on), Some(packs)) => {
                    packs.set_on(&self.store, &self.engine, on);
                    json!({ "ok": true })
                }
                _ => json!({ "error": "on must be true or false" }),
            },
            // Site fixes: each change goes to Shield at once, for the requests and frames to
            // come.
            "importRecipe" => {
                let text = body["json"].as_str().unwrap_or_default();
                let today = &logfile::utc_now()[..10];
                match self.recipes.import(&self.store, text, today) {
                    Ok(id) => {
                        self.recipes.apply(&self.lists.shield);
                        json!({ "ok": true, "id": id })
                    }
                    Err(why) => json!({ "error": why }),
                }
            }
            "setRecipe" | "rollBackRecipe" | "deleteRecipe" => {
                let id = body["id"].as_str().unwrap_or_default();
                let done = match (command, body["on"].as_bool()) {
                    ("setRecipe", Some(on)) => self.recipes.set_enabled(&self.store, id, on),
                    ("rollBackRecipe", _) => self.recipes.roll_back(&self.store, id),
                    ("deleteRecipe", _) => self.recipes.delete(&self.store, id),
                    _ => false,
                };
                if !done {
                    return json!({ "error": "no such recipe, or nothing to do" });
                }
                self.recipes.apply(&self.lists.shield);
                json!({ "ok": true })
            }
            "setList" => {
                let (Some(id), Some(on)) = (body["id"].as_str(), body["on"].as_bool()) else {
                    return json!({ "error": "id and on are needed" });
                };
                match self.lists.choose(&self.engine, &self.store, id, on) {
                    true => json!({ "ok": true }),
                    false => json!({ "error": "unknown list" }),
                }
            }
            // "Update now": every list that is on, fresh or not. The page asks `get` again for
            // how it went.
            "updateLists" => {
                self.lists.update_now(&self.engine);
                json!({ "ok": true })
            }
            // Settings › History: off records nothing from now on; a period deletes what is older
            // at once.
            "setHistory" => {
                if let Some(on) = body["on"].as_bool() {
                    self.history_off = !on;
                    self.store.set(HISTORY_ON, &on);
                    if !on {
                        self.history.close_all(now());
                    }
                }
                if let Some(text) = body["days"].as_str() {
                    let Some(days) = history_days(text) else {
                        return json!({ "error": "not a period Settings offers" });
                    };
                    self.history_days = days;
                    self.store.set(HISTORY_DAYS, &text.to_owned());
                    self.expire_history();
                }
                json!({ "ok": true })
            }
            // Settings › History: a site the user once asked never to suggest is suggested again.
            "suggestAgain" => match body["site"].as_str() {
                Some(site) => {
                    self.history.never_suggest(site, false);
                    self.save_never_suggested();
                    json!({ "ok": true })
                }
                None => json!({ "error": "site is needed" }),
            },
            "setTabAgeing" => {
                if let Some(text) = body["staleDays"].as_str() {
                    let Some(days) = stale_days(text) else {
                        return json!({ "error": "not a number of days Settings offers" });
                    };
                    self.stale_days = days;
                    self.store.set(TABS_STALE_DAYS, &text.to_owned());
                }
                if let Some(text) = body["shelveDays"].as_str() {
                    let Some(days) = shelve_days(text) else {
                        return json!({ "error": "not a number of days Settings offers" });
                    };
                    self.shelve_days = days;
                    self.store.set(TABS_SHELVE_DAYS, &text.to_owned());
                }
                json!({ "ok": true })
            }
            // The storage manager (Settings › Sites): a reading started, read, sites cleared.
            // Settings › Bookmarks: the list, newest first, and one deleted.
            "bookmarks" => {
                let marks = self.bookmarks.iter().rev();
                let marks = marks.map(
                    |b| json!({ "id": b.id, "url": b.url, "title": b.title, "folder": b.folder }),
                );
                json!({ "bookmarks": marks.collect::<Vec<_>>() })
            }
            // Settings › Personas (D158): each regular persona's identity, a fresh one drawn for
            // Regenerate, and an edited one saved. Burners stay as they were drawn.
            "personas" => {
                let personas = self.personas.iter().filter(|p| !p.burner);
                let personas = personas.map(|p| {
                    json!({ "id": p.id, "label": p.label, "colour": p.colour, "symbol": p.symbol, "character": p.character })
                });
                json!({ "personas": personas.collect::<Vec<_>>() })
            }
            "drawCharacter" => match self.identity.as_ref().map(IdentityPack::draw_random) {
                Some(Ok(character)) => json!({ "character": character }),
                _ => json!({ "error": "No identity could be drawn." }),
            },
            "setCharacter" => self.set_character(body),
            // Import from another browser on this computer (Settings › Bookmarks).
            // Import from another browser on this computer (Settings › Bookmarks, the welcome
            // page): its profiles and the personas sign-ins can go into; then one profile, or
            // every one (`all`), only on the user's click (D156).
            "importSources" => {
                let found = import_sources().into_iter();
                let found = found.map(|s| json!({ "id": s.id, "name": s.name }));
                let personas = self.personas.iter().filter(|p| !p.burner);
                let personas = personas.map(|p| json!({ "id": p.id, "label": p.label }));
                json!({
                    "sources": found.collect::<Vec<_>>(),
                    "personas": personas.collect::<Vec<_>>(),
                })
            }
            "importBrowser" => {
                let id = body["source"].as_str().unwrap_or_default();
                let sources: Vec<_> = (import_sources().into_iter())
                    .filter(|s| id == "all" || s.id == id)
                    .collect();
                if sources.is_empty() {
                    return json!({ "error": "that browser was not found" });
                }
                let persona = self.import_persona(body["persona"].as_str().unwrap_or_default());
                let on = |name: &str| body[name].as_bool().unwrap_or(false);
                let results: Vec<Value> = (sources.iter())
                    .map(|source| self.import_from(source, on, &persona))
                    .collect();
                self.push_state();
                json!({ "ok": true, "results": results })
            }
            "deleteBookmark" => {
                let id = body["id"].as_i64().unwrap_or_default();
                let before = self.bookmarks.len();
                self.bookmarks.retain(|b| b.id != id);
                if self.bookmarks.len() != before {
                    self.store.delete_bookmark(id);
                }
                self.push_state();
                json!({ "ok": self.bookmarks.len() != before })
            }
            "storageScan" => {
                self.storage_scan();
                json!({ "ok": true })
            }
            "storageSites" => {
                let personas = &self.personas;
                let label = |id: &str| {
                    let found = personas.iter().find(|p| p.id == id);
                    found.map_or_else(|| id.to_owned(), |p| p.label.clone())
                };
                self.storage.json(label)
            }
            "storageClear" => {
                let items = body["items"].as_array().map_or(&[][..], Vec::as_slice);
                let pairs = items.iter().filter_map(|item| {
                    let persona = item["persona"].as_str()?;
                    Some((persona.to_owned(), item["site"].as_str()?.to_owned()))
                });
                let pairs: Vec<(String, String)> = pairs.collect();
                json!({ "cleared": self.storage_clear(&pairs) })
            }
            // Settings › Gestures (D174): the list and options; all of them changed at once;
            // wait for a stroke drawn on the page for an action.
            "gestures" => self.gesture_list(),
            "setGestures" => self.set_gestures(body),
            "recordGesture" => self.record_gesture(body),
            // Settings › Shortcuts: the list; wait for a key for one; its own keys back.
            "shortcuts" => self.shortcut_list(),
            "recordShortcut" => match REBINDABLE.iter().find(|r| body["name"] == r.0) {
                Some(r) => {
                    self.recording = Some(r.0);
                    self.shortcut_list()
                }
                None => json!({ "error": "no such shortcut" }),
            },
            "resetShortcut" => {
                self.recording = None;
                self.shortcuts
                    .reset(body["name"].as_str().unwrap_or_default());
                self.store.set(SHORTCUTS, &self.shortcuts.to_text());
                self.shortcut_list()
            }
            "setStrip" => match body["on"].as_bool() {
                Some(on) => {
                    self.strip_default = on;
                    self.store.set(TABS_STRIP, &on);
                    json!({ "ok": true })
                }
                None => json!({ "error": "on must be true or false" }),
            },
            "setTheme" => match body["theme"].as_str().and_then(pages::Theme::named) {
                Some(theme) => {
                    self.theme = theme;
                    self.store.set(THEME, &theme.name().to_owned());
                    self.reload_styles();
                    json!({ "ok": true })
                }
                None => json!({ "error": "theme must be dark, light or system" }),
            },
            // The user stylesheet (D118): shown in its folder (made first if there is none),
            // and taken again by every page after an edit.
            "showUserCss" => {
                let file = &self.user_css;
                if !file.exists()
                    && let Err(e) = std::fs::write(file, USER_CSS_START)
                {
                    return json!({ "error": format!("Cannot make {}: {e}", file.display()) });
                }
                reveal(file);
                json!({ "ok": true })
            }
            // Windows' own page for Renegade's defaults (D166): an app may not set them itself.
            "makeDefault" => {
                open_default_apps();
                json!({ "ok": true })
            }
            "applyUserCss" => {
                self.reload_styles();
                json!({ "ok": true })
            }
            // The vault's saved details for forms.
            "addIdentity" => match self.logins.add_identity(body) {
                Ok(()) => json!({ "ok": true, "identities": self.logins.identities() }),
                Err(e) => json!({ "error": e }),
            },
            "deleteIdentity" => match body["id"].as_i64() {
                Some(id) if self.logins.delete_identity(id) => {
                    json!({ "ok": true, "identities": self.logins.identities() })
                }
                _ => json!({ "error": "no such details" }),
            },
            // The vault's suggested passwords: length and character classes.
            "setGenerator" => {
                let on = |name: &str| body[name].as_bool().unwrap_or(false);
                let length = body["length"]
                    .as_u64()
                    .and_then(|l| usize::try_from(l).ok());
                let recipe = length.and_then(|length| {
                    renegade_vault::generator::Recipe::new(
                        length,
                        on("lower"),
                        on("upper"),
                        on("digits"),
                        on("symbols"),
                    )
                });
                match recipe {
                    Some(recipe) => {
                        self.logins.recipe = recipe;
                        self.store.set(VAULT_GENERATOR, &recipe.to_text());
                        json!({ "ok": true })
                    }
                    None => {
                        json!({ "error": "a length from 8 to 64 and one kind of character at least" })
                    }
                }
            }
            "setBreachCheck" => match body["on"].as_bool() {
                Some(on) => {
                    self.logins.breach_on = on;
                    self.store.set(VAULT_BREACH_CHECK, &on);
                    json!({ "ok": true })
                }
                None => json!({ "error": "on or off" }),
            },
            "setSuggestions" => match body["on"].as_bool() {
                Some(on) => {
                    self.suggestions = on;
                    self.store.set(SEARCH_SUGGESTIONS, &on);
                    json!({ "ok": true })
                }
                None => json!({ "error": "on must be true or false" }),
            },
            "setSecureDns" => match body["on"].as_bool() {
                Some(on) => {
                    self.secure_dns = on;
                    self.store.set(SECURE_DNS, &on);
                    self.engine.set_secure_dns(on);
                    json!({ "ok": true })
                }
                None => json!({ "error": "on must be true or false" }),
            },
            // SponsorBlock: frames take the change from their next document on.
            "setSponsorBlock" => match body["mode"].as_str().and_then(sponsorblock::Mode::named) {
                Some(mode) => {
                    self.sponsor_mode = mode;
                    self.store.set(SPONSORBLOCK, &mode.name().to_owned());
                    self.lists.shield.set_sponsor_mode(mode);
                    json!({ "ok": true })
                }
                None => json!({ "error": "mode must be skip, mark or off" }),
            },

            // D42's way back: a site whose tabs are never frozen. Given as a site or a URL.
            "setKeepRunning" => {
                let given = body["site"].as_str().unwrap_or_default().trim();
                let url = match given.contains("://") {
                    true => given.to_owned(),
                    false => format!("https://{given}/"),
                };
                let (Some(site), Some(on)) = (renegade_shield::site(&url), body["on"].as_bool())
                else {
                    return json!({ "error": "a site and on are needed" });
                };
                self.keep_running.retain(|s| *s != site);
                if on {
                    self.keep_running.push(site);
                    self.keep_running.sort();
                }
                self.store.set(KEEP_RUNNING, &self.keep_running.join(" "));
                self.engine.set_keep_running(&self.keep_running);
                json!({ "ok": true, "keepRunning": self.keep_running })
            }
            "setSearchEngine" => match body["id"].as_str() {
                Some(id) if self.engines.contains(id) => {
                    self.search_engine = id.to_owned();
                    self.store.set(SEARCH_ENGINE, &self.search_engine);
                    json!({ "ok": true })
                }
                _ => json!({ "error": "unknown search engine" }),
            },
            _ => json!({ "error": "unknown command" }),
        }
    }

    /// Layer 3's attribution: the scripts that put back what `rule` hid on the page at `page`.
    /// Refused on the site from the next load, as Shield's automatic recipe, where that is
    /// plain (`renegade_shield::reinsert`); named in the ledger either way.
    fn reinserted(&mut self, view: ViewId, page: &str, rule: &str, scripts: &[String]) {
        let owners = self.lists.shield.owners();
        let refusal = renegade_shield::reinsert::refusal(page, scripts, &owners);
        let fix = |filter| json!({ "filters": [filter] });
        let entry = match refusal.map(|filter| self.learn(view, page, fix(filter))) {
            Some(Ok(id)) => {
                log::info!("Shield: a script that put an ad back is refused from now on ({id})");
                format!(
                    "layer 3: {} put back {rule}: refused from the next load",
                    scripts[0]
                )
            }
            Some(Err(_)) => format!("layer 3: {} put back {rule}", scripts[0]),
            None => format!("layer 3: {} put back {rule}", scripts.join(" < ")),
        };
        self.note(view, LAYER3_LEDGER, entry);
    }

    /// The 1×1 image heuristic: a request of tab `view` Shield measured came back as `mime`,
    /// `bytes` long. A tracking pixel (`renegade_shield::pixel`) is refused on the page's site
    /// from the next load, as Shield's automatic recipe, and named in the ledger.
    fn loaded(&mut self, view: ViewId, request: &Request, mime: &str, bytes: i64) {
        let Some(filter) = renegade_shield::pixel(request, mime, bytes) else {
            return;
        };
        if !self.learned.insert(filter.clone()) {
            return; // the same pixel again, before its refusal applies
        }
        let address = request.url.split('?').next().unwrap_or_default();
        let page = match request.page.is_empty() {
            true => &request.source,
            false => &request.page,
        };
        let entry = match self.learn(view, page, json!({ "filters": [filter] })) {
            Ok(id) => {
                log::info!("Shield: a tracking pixel is refused from now on ({id})");
                format!("tracking pixel {address}: refused from the next load")
            }
            Err(_) => format!("tracking pixel {address}"),
        };
        self.note(view, PIXEL_LEDGER, entry);
    }

    /// Adds `fix` (`filters`, `steps`…) to Shield's automatic recipe for the site of `page`,
    /// shown in tab `view`, and puts it on trial: the verifier judges it on the site's next
    /// page. Its id, or why the validator refused it.
    fn learn(&mut self, view: ViewId, page: &str, fix: Value) -> Result<String, String> {
        let site = renegade_shield::site(page).ok_or("no site")?;
        let today = &logfile::utc_now()[..10];
        let added = self
            .recipes
            .add(&self.store, Origin::Auto, &site, fix, today);
        let id = added.inspect_err(|e| log::warn!("Shield's automatic recipe was refused: {e}"))?;
        self.recipes.apply(&self.lists.shield);
        let text = self
            .tabs
            .iter()
            .find(|t| t.view == view)
            .map_or(0, |t| t.text);
        if text > 0 {
            let after = self.page_starts;
            let trial = Trial {
                id: id.clone(),
                text,
                after,
            };
            self.trials.insert(site, trial);
        }
        Ok(id)
    }

    /// Puts `entry` in tab `view`'s ledger under `key`, once.
    /// SponsorBlock: the segments of video `id` for a frame's agent (`[category, start, end]`),
    /// or a word to ask again shortly while the lookup runs. ponytail: the agent asks again
    /// (every half second, for some seconds); an engine message to a frame would save the
    /// round trips.
    fn segments(&mut self, pack: &sponsorblock::Pack, id: &str) -> String {
        let engine = &self.engine;
        let found = self
            .lookups
            .segments(pack, id, Instant::now(), |url| engine.fetch(url));
        let answer = match found {
            Some(segments) => {
                let segments: Vec<Value> = segments
                    .iter()
                    .map(|s| json!([s.category, s.start, s.end]))
                    .collect();
                json!({ "sb": { "id": id, "segments": segments } })
            }
            None => json!({ "sb": { "id": id, "wait": true } }),
        };
        answer.to_string()
    }

    /// SponsorBlock skipped a segment in tab `view`: a line in the page's ledger, counted with
    /// what Shield changed on the page. The way back is the agent's (Undo, or seeking into it);
    /// a skip the user undid leaves the ledger, as the segment plays.
    fn skipped(&mut self, view: ViewId, label: &str, start: f64, end: f64, undone: bool) {
        let Some(tab) = self.tab_mut(view) else {
            return;
        };
        let kept = tab.hidden.entry(SPONSOR_LEDGER.to_owned()).or_default();
        let entry = format!(
            "SponsorBlock: skipped {label}, {} to {}",
            clock(start),
            clock(end)
        );
        if undone {
            let Some(at) = kept.rules.iter().rposition(|(rule, _)| *rule == entry) else {
                return;
            };
            kept.rules.remove(at);
            kept.elements = kept.elements.saturating_sub(1);
        } else if kept.rules.len() < 100 {
            kept.rules.push((entry, 1));
            kept.elements = kept.elements.saturating_add(1);
        } else {
            return;
        }
        self.changed();
    }

    fn note(&mut self, view: ViewId, key: &str, entry: String) {
        if let Some(tab) = self.tab_mut(view) {
            let kept = tab.hidden.entry(key.to_owned()).or_default();
            if !kept.rules.iter().any(|(r, _)| *r == entry) {
                kept.rules.push((entry, 1));
            }
            self.changed();
        }
    }

    /// The verifier (station 7): what the agent of the page at `page` in tab `view` found once
    /// it settled. Its own fixes go in the ledger and in the site's `verifier` recipe; refused
    /// scripts the page missed get their stand-ins, in the page at once (the answer) and in the
    /// recipe; an automatic recipe on trial is judged.
    fn verify(&mut self, view: ViewId, page: &str, mut health: Health) -> Option<String> {
        let site = renegade_shield::site(page)?;
        // An AI fix's fingerprint is Upkeep's (D98), not a sign the page broke.
        let (drift, failed) = std::mem::take(&mut health.failed)
            .into_iter()
            .partition::<Vec<_>, _>(|p| p.starts_with("match "));
        health.failed = failed;
        let today = logfile::utc_now()[..10].to_owned();
        let mut ledger: Vec<String> = health.fixes.iter().map(Fix::ledger).collect();
        // Refused scripts that would have defined what the page missed: `block → redirect`.
        let refused: Vec<String> = self
            .tab_ref(view)
            .map(|tab| {
                let refused = tab
                    .requests
                    .iter()
                    .filter(|(r, v)| r.kind == ResourceKind::Script && *v == Verdict::Block);
                refused.map(|(r, _)| r.url.clone()).collect()
            })
            .unwrap_or_default();
        let refused: Vec<&str> = refused.iter().map(String::as_str).collect();
        let stand_ins = match health.missing.is_empty() {
            true => Vec::new(),
            false => self
                .lists
                .shield
                .stand_ins_for(page, &refused, &health.missing),
        };
        for (name, _) in &stand_ins {
            ledger.push(format!(
                "verifier: {name} stands in for a refused script the page needed"
            ));
        }
        let (mut filters, steps) = renegade_shield::verifier::kept(&site, &health.fixes);
        filters.extend(stand_ins.iter().map(|(_, rule)| rule.clone()));
        if !filters.is_empty() || !steps.is_empty() {
            let fix = json!({ "filters": filters, "steps": steps });
            let kept = self
                .recipes
                .add(&self.store, Origin::Verifier, &site, fix, &today);
            match kept {
                Ok(id) => log::info!("Shield's verifier kept a fix for the site ({id})"),
                Err(e) => log::warn!("the verifier's fix was refused: {e}"),
            }
            self.recipes.apply(&self.lists.shield);
        }
        for probe in &health.failed {
            ledger.push(format!("verifier: probe failed: {probe}"));
        }
        // An automatic recipe on trial, on a page that started after it was made: refused if
        // the page lost a third of its text or a recipe's probe failed.
        let started = self.tab_ref(view).map_or(0, |t| t.started);
        // Nothing of a burner's visits is kept.
        if !self.in_burner(view) {
            (self.recipes).upkeep(&self.store, &site, started, page, &drift);
            // A visit checks the fix as well as Upkeep's schedule would (D148).
            if self.recipes.upkept().contains(&site.as_str()) {
                self.recipes.check(&self.store, &site, now());
            }
            self.upkeep_reask(view, &site);
        }
        let mut reload = false;
        let mut judged = None;
        if let Some(trial) = self.trials.get(&site).filter(|t| started > t.after) {
            let lost = u64::from(health.text) * 10 < u64::from(trial.text) * 7;
            // Forge's ad check (D107): an AI fix that found nothing on the page left its ads.
            let missed =
                trial.id.starts_with("forge:") && self.recipes.matched_nothing(&trial.id, &drift);
            let why = match (lost, health.failed.first()) {
                (true, _) => format!(
                    "the page lost {}% of its text",
                    100 - u64::from(health.text) * 100 / u64::from(trial.text).max(1)
                ),
                (_, Some(probe)) => format!("a probe failed: {probe}"),
                _ if missed => {
                    "none of its selectors found an element on the page, so the ads stayed".into()
                }
                _ => String::new(),
            };
            judged = Some((trial.id.clone(), why));
            if lost || missed || !health.failed.is_empty() {
                let id = trial.id.clone();
                self.recipes.take_back(&self.store, &id);
                self.recipes.apply(&self.lists.shield);
                log::info!("Shield's automatic recipe failed its trial and was taken back ({id})");
                let said = match lost || !health.failed.is_empty() {
                    true => "the page broke with it",
                    false => "it found nothing on the page",
                };
                ledger.push(format!("verifier: took back {id}: {said}"));
                reload = true;
            } else {
                ledger.push(format!("verifier: {} passed its trial", trial.id));
            }
            self.trials.remove(&site);
        }
        if let Some((id, why)) = judged.filter(|(id, _)| id.starts_with("forge:")) {
            self.forge_judged(&id, why);
        }
        // The main document's error probe: the page came back with an error once Shield had
        // taken parameters off its address. Loaded again as asked, and kept so for this run.
        // (A redirect tracker Shield skipped is not stepped back: its destination would answer
        // the same.)
        let place = |url: &str| url.split(['?', '#']).next().unwrap_or_default().to_owned();
        let shown = page.split('#').next().unwrap_or_default();
        log::debug!("verifier: {shown} came back with {}", health.status);
        let asked = self
            .tab_ref(view)
            .and_then(|tab| tab.document.clone())
            .filter(|(asked, to)| health.status >= 400 && to == shown && place(asked) == place(to))
            .map(|(asked, _)| asked);
        // And for good: the site's `verifier` recipe keeps the page's place (its address up to
        // the query, whatever the query) as asked, in Settings › Shield › Site fixes to switch
        // off or delete. ponytail: kept on the error, before the page loaded as asked was seen to
        // pass; if that errs too, the recipe only leaves parameters on one place of the site.
        let mut kept = None;
        if let Some(asked) = &asked {
            self.lists.shield.keep_address(asked);
            let fix = json!({ "asked": [asked_pattern(asked)] });
            let added = self
                .recipes
                .add(&self.store, Origin::Verifier, &site, fix, &today);
            match added {
                Ok(id) => kept = Some(id),
                Err(e) => log::warn!("the verifier's fix was refused: {e}"),
            }
            self.recipes.apply(&self.lists.shield);
        }
        let tab = self.tab_mut(view)?;
        tab.text = health.text;
        // In the ledger of the page loaded as asked.
        if asked.is_some() {
            let status = health.status;
            let good = kept.map_or(String::new(), |id| format!(", from now on ({id})"));
            tab.carried.push(format!(
                "verifier: the page came back with an error ({status}) without the parameters Shield took off: loaded as asked{good}"
            ));
        }
        let entry = tab.hidden.entry(VERIFIER_LEDGER.to_owned()).or_default();
        for line in ledger {
            if !entry.rules.iter().any(|(r, _)| *r == line) {
                entry.rules.push((line, 1));
            }
        }
        // The loop guard: at most `VERIFIER_RELOADS` of the verifier's own reloads a page.
        let url = tab.url.clone();
        if tab.reloads.0 != url {
            tab.reloads = (url, 0);
        }
        let again = reload || asked.is_some();
        if again && tab.reloads.1 < VERIFIER_RELOADS {
            tab.reloads.1 += 1;
            match &asked {
                Some(asked) => self.engine.navigate(view, asked),
                None => self.engine.nav(view, Nav::ReloadFresh),
            }
        } else if again {
            let url = tab.url.clone();
            let entry = tab.hidden.entry(VERIFIER_LEDGER.to_owned()).or_default();
            entry
                .rules
                .push(("verifier: needs attention (reloaded twice)".to_owned(), 1));
            self.hint("clean", view, &url);
        }
        self.changed();
        let names: Vec<&str> = stand_ins.iter().map(|(name, _)| name.as_str()).collect();
        (!names.is_empty()).then(|| json!({ "standins": names }).to_string())
    }

    /// After every change: the shell sees it, the store saves it.
    fn changed(&mut self) {
        self.push_state();
        self.save_session();
        self.save_history();
    }

    /// Tab `view`, its site, and the origins of that site Renegade knows of (or only the page's
    /// own, `exact`).
    fn scrub_target(&self, view: ViewId, exact: bool) -> Option<(ViewId, String, Vec<String>)> {
        let tab = self.tabs.iter().find(|t| t.view == view)?;
        let site = renegade_shield::site(&tab.url)?;
        let origins = if exact {
            vec![scrub::origin(&tab.url)?]
        } else {
            let requests = tab.requests.iter().map(|(r, _)| r.url.as_str());
            let history = self.history.site_urls(&site).into_iter();
            let urls = std::iter::once(tab.url.as_str())
                .chain(requests)
                .chain(history);
            scrub::origins(&site, urls)
        };
        Some((tab.view, site, origins))
    }

    /// Clears `what` for the site of tab `view`'s page, then loads the page again past the cache.
    /// With `all`, the site is cleared in every other persona too, through a tab of each; a
    /// persona with no tab open is skipped, and named in the reply.
    fn scrub(&mut self, view: ViewId, what: scrub::What, exact: bool, all: bool) -> Value {
        let Some((view, site, origins)) = self.scrub_target(view, exact) else {
            return json!({ "error": "not a web page" });
        };
        let mut skipped = Vec::new();
        if all {
            let own = self
                .tabs
                .iter()
                .find(|t| t.view == view)
                .map(|t| t.persona.clone());
            let others: Vec<(String, String)> = (self.personas.iter())
                .filter(|p| !p.burner && Some(&p.id) != own.as_ref())
                .map(|p| (p.id.clone(), p.label.clone()))
                .collect();
            for (persona, label) in others {
                match self
                    .tabs
                    .iter()
                    .find(|t| t.persona == persona)
                    .map(|t| t.view)
                {
                    Some(through) => self.clear_quietly(through, &site, &origins, what),
                    None => skipped.push(label),
                }
            }
        }
        let mut fixes = 0;
        if what.site_fixes {
            fixes = self.recipes.forget_site(&self.store, &site);
            self.recipes.apply(&self.lists.shield);
        }
        if what.history {
            self.history.forget_site(&site);
            self.favicons.forget_site(&site);
        }
        let commands = what.commands(&origins);
        for (method, params) in &commands {
            let id = self.engine.devtools(view, method, params);
            let asked = match *method {
                scrub::LIST_COOKIES => Asked::Cookies(view, site.clone()),
                _ => Asked::Clear(view),
            };
            self.asked.insert(id, asked);
        }
        log::info!(
            "Scrub: {} commands for {} origins",
            commands.len(),
            origins.len()
        );
        match commands.len() {
            0 => self.engine.nav(view, Nav::ReloadFresh),
            n => *self.scrubbing.entry(view).or_default() += n,
        }
        json!({ "ok": true, "origins": origins.len(), "siteFixes": fixes, "skipped": skipped })
    }

    fn scrub_panel(&mut self) -> Value {
        let view = self.tabs.get(self.active).map(|t| t.view);
        let Some((view, site, origins)) = view.and_then(|v| self.scrub_target(v, false)) else {
            return json!({ "error": "not a web page" });
        };
        // A reading still under way is forgotten: its answers no longer count.
        self.asked.retain(|_, asked| !matches!(asked, Asked::Usage));
        self.sizing = (0, origins.len());
        for origin in &origins {
            let params = json!({ "origin": origin }).to_string();
            let id = self
                .engine
                .devtools(view, "Storage.getUsageAndQuota", &params);
            self.asked.insert(id, Asked::Usage);
        }
        let saved = self.scrub_rules.presets.iter();
        let saved: Vec<Value> = saved
            .map(|(name, what)| json!({ "name": name, "what": what.to_json() }))
            .collect();
        let rule = scrub::rule_json(&self.scrub_rules.rule(&site));
        json!({ "site": site, "origins": origins, "rule": rule, "presets": saved })
    }

    fn save_scrub_rules(&self) {
        self.store
            .set(SCRUB_RULES, &self.scrub_rules.to_json().to_string());
    }

    /// `what`'s DevTools commands for `site`'s `origins`, through tab `view` (any tab of the
    /// persona), with nothing after them: no reload. Its history and site fixes are not touched.
    fn clear_quietly(&mut self, view: ViewId, site: &str, origins: &[String], what: scrub::What) {
        for (method, params) in what.commands(origins) {
            let id = self.engine.devtools(view, method, &params);
            let asked = match method {
                scrub::LIST_COOKIES => Asked::BounceCookies(view, site.to_owned()),
                _ => Asked::Bounced,
            };
            self.asked.insert(id, asked);
        }
    }

    /// Never cache: tab `view` runs with the cache disabled while it shows a site with that
    /// rule, and with it enabled again elsewhere. ponytail: switched when the address changes,
    /// so the first page of the site may still come from the cache; its loads after it do not.
    fn never_cache(&mut self, view: ViewId) {
        let Some(tab) = self.tabs.iter().find(|t| t.view == view) else {
            return;
        };
        let site = renegade_shield::site(&tab.url);
        let want = site.is_some_and(|site| self.scrub_rules.rule(&site).never_cache);
        if want == self.cache_off.contains(&view) {
            return;
        }
        let params = json!({ "cacheDisabled": want }).to_string();
        let id = self
            .engine
            .devtools(view, "Network.setCacheDisabled", &params);
        self.asked.insert(id, Asked::Bounced);
        if want {
            self.cache_off.insert(view);
        } else {
            self.cache_off.remove(&view);
        }
    }

    /// A tab of `site` in `persona` closed: if it was the last there and the site has a rule for
    /// closing, it runs: its history and site fixes now, the rest through another tab of the
    /// persona, or the next one that opens.
    fn site_tab_closed(&mut self, persona: &str, site: &str, origins: Vec<String>) {
        let Some(what) = self.scrub_rules.on_close(site) else {
            return;
        };
        let of_site = |t: &Tab| renegade_shield::site(&t.url).as_deref() == Some(site);
        if self.all_tabs().any(|t| t.persona == persona && of_site(t)) {
            return;
        }
        log::info!("Scrub: the site's last tab closed, its rule runs");
        if what.site_fixes {
            self.recipes.forget_site(&self.store, site);
            self.recipes.apply(&self.lists.shield);
        }
        if what.history {
            self.history.forget_site(site);
            self.favicons.forget_site(site);
        }
        let through = self.all_tabs().find(|t| t.persona == persona && !t.lazy);
        match through.map(|t| t.view) {
            Some(view) => self.clear_quietly(view, site, &origins, what),
            None => {
                (self.waiting_scrubs).push((persona.to_owned(), site.to_owned(), origins, what))
            }
        }
    }

    /// The scrubs waiting for a tab of `persona` go through `view`.
    fn run_waiting_scrubs(&mut self, persona: &str, view: ViewId) {
        let waiting = std::mem::take(&mut self.waiting_scrubs);
        let (now, later): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|w| w.0 == persona);
        self.waiting_scrubs = later;
        for (_, site, origins, what) in now {
            self.clear_quietly(view, &site, &origins, what);
        }
    }

    /// A DevTools command was answered.
    fn answered(&mut self, id: u64, result: Result<String, String>) {
        let Some(asked) = self.asked.remove(&id) else {
            return;
        };
        if let Err(e) = &result {
            log::warn!("Scrub: a DevTools command failed: {e}");
        }
        match asked {
            // The site's cookies are deleted, and wait their turn with the rest.
            Asked::Cookies(view, site) => {
                let listed = result.as_deref().unwrap_or_default();
                let deletes = scrub::cookie_deletes(&site, listed);
                for params in &deletes {
                    let id = self.engine.devtools(view, "Network.deleteCookies", params);
                    self.asked.insert(id, Asked::Clear(view));
                }
                *self.scrubbing.entry(view).or_default() += deletes.len();
                self.answered_clear(view);
            }
            Asked::Clear(view) => self.answered_clear(view),
            Asked::BounceCookies(view, site) => {
                let listed = result.as_deref().unwrap_or_default();
                for params in scrub::cookie_deletes(&site, listed) {
                    let id = self.engine.devtools(view, "Network.deleteCookies", &params);
                    self.asked.insert(id, Asked::Bounced);
                }
            }
            Asked::Bounced => {}
            Asked::StorageUsage(persona, site) => {
                let bytes = result.as_deref().map_or(0, scrub::usage);
                let row = self.storage.row(&persona, &site);
                row.bytes = Some(row.bytes.unwrap_or(0) + bytes);
                self.storage.pending = self.storage.pending.saturating_sub(1);
            }
            Asked::GestureLink(view) => self.gesture_link(view, result),
            Asked::StorageCookies(persona, view) => {
                self.storage.pending = self.storage.pending.saturating_sub(1);
                let listed = result.as_deref().unwrap_or_default();
                for (site, count) in storage::cookie_sites(listed) {
                    let row = self.storage.row(&persona, &site);
                    row.cookies = count;
                    if row.origins.is_empty() {
                        // A site only its cookies tell of: its own origin is measured.
                        let origin = format!("https://{site}");
                        row.origins.push(origin.clone());
                        row.bytes = Some(0);
                        self.ask_usage(view, &persona, &site, &origin);
                    }
                }
            }
            Asked::Usage => {
                let (bytes, left) = &mut self.sizing;
                *bytes += result.as_deref().map_or(0, scrub::usage);
                *left = left.saturating_sub(1);
                if *left == 0 {
                    let bytes = *bytes;
                    self.dispatch(json!({ "type": "scrubSizes", "storage": bytes }));
                }
            }
        }
    }

    /// A new reading for the storage manager: each persona's sites (from the history and its
    /// open tabs, then its cookies), measured through a tab of the persona.
    fn storage_scan(&mut self) {
        self.asked.retain(|_, asked| {
            !matches!(asked, Asked::StorageUsage(..) | Asked::StorageCookies(..))
        });
        self.storage = storage::Scan::default();
        // Every persona, and any an open tab is in; never a burner's.
        let mut personas: Vec<String> = (self.personas.iter())
            .filter(|p| !p.burner)
            .map(|p| p.id.clone())
            .collect();
        for tab in self.tabs.iter().filter(|t| !self.in_burner(t.view)) {
            if !personas.contains(&tab.persona) {
                personas.push(tab.persona.clone());
            }
        }
        for persona in personas {
            let tabs: Vec<(String, i64)> = (self.tabs.iter())
                .filter(|t| t.persona == persona)
                .map(|t| (t.url.clone(), t.viewed))
                .collect();
            let mut sites = self.history.sites_in(&persona);
            let open = tabs
                .iter()
                .filter_map(|(url, viewed)| renegade_shield::site(url).map(|site| (site, *viewed)));
            sites.extend(open);
            let view = (self.tabs.iter()).find(|t| t.persona == persona);
            let view = view.map(|t| t.view);
            for (site, last) in sites {
                let urls = (self.history.site_urls(&site).into_iter())
                    .chain(tabs.iter().map(|(url, _)| url.as_str()));
                let origins = scrub::origins(&site, urls);
                let row = self.storage.row(&persona, &site);
                row.last = row.last.max(last);
                if row.origins.is_empty() {
                    row.origins.clone_from(&origins);
                    if let Some(view) = view {
                        row.bytes = Some(0);
                        for origin in &origins {
                            self.ask_usage(view, &persona, &site, origin);
                        }
                    }
                }
            }
            if let Some(view) = view {
                let id = self.engine.devtools(view, scrub::LIST_COOKIES, "{}");
                self.asked.insert(id, Asked::StorageCookies(persona, view));
                self.storage.pending += 1;
            }
        }
    }

    fn ask_usage(&mut self, view: ViewId, persona: &str, site: &str, origin: &str) {
        let params = json!({ "origin": origin }).to_string();
        let id = (self.engine).devtools(view, "Storage.getUsageAndQuota", &params);
        let asked = Asked::StorageUsage(persona.to_owned(), site.to_owned());
        self.asked.insert(id, asked);
        self.storage.pending += 1;
    }

    /// Each (persona, site)'s storage, service workers and cookies cleared, through a tab of the
    /// persona, and its row gone from the reading. Its history and site fixes stay (that is
    /// Scrub's "Forget site"). Returns how many were cleared.
    fn storage_clear(&mut self, pairs: &[(String, String)]) -> usize {
        let what = scrub::What {
            storage: true,
            service_workers: true,
            cookies: true,
            ..Default::default()
        };
        let mut cleared = 0;
        for (persona, site) in pairs {
            let view = (self.tabs.iter()).find(|t| &t.persona == persona);
            let Some(view) = view.map(|t| t.view) else {
                continue;
            };
            let at =
                (self.storage.rows.iter()).position(|r| &r.persona == persona && &r.site == site);
            let Some(at) = at else {
                continue;
            };
            let row = self.storage.rows.remove(at);
            self.clear_quietly(view, site, &row.origins, what);
            cleared += 1;
        }
        log::info!("storage manager: cleared {cleared} sites");
        cleared
    }

    /// One of a scrub's commands is done: the last loads the page again, past the cache.
    fn answered_clear(&mut self, view: ViewId) {
        let left = self.scrubbing.entry(view).or_default();
        *left = left.saturating_sub(1);
        if *left == 0 {
            self.scrubbing.remove(&view);
            self.engine.nav(view, Nav::ReloadFresh);
        }
    }

    /// Tab `view`'s page showed an icon (D159): its host's, from now on. Kept on disk unless the
    /// tab is a burner's, or the history is off, like the history the icon belongs to.
    fn favicon_changed(&mut self, view: ViewId, png: Vec<u8>) {
        let Some(url) = self.tab_mut(view).map(|t| t.url.clone()) else {
            return;
        };
        let Some(host) = renegade_shield::host(&url) else {
            return;
        };
        if !self.favicons.set(&host, png) {
            return;
        }
        if !self.history_off && !self.in_burner(view) && !self.is_check(view) {
            let site = renegade_shield::site(&url).unwrap_or_else(|| host.clone());
            if let Some(png) = self.favicons.png(&host) {
                self.store.save_favicon(&host, &site, png.to_vec());
            }
        }
    }

    /// Deletes the visits older than the history keeps them, for good, and the shelf's items
    /// shelved before then.
    fn expire_history(&mut self) {
        let now = now();
        self.expired_at = now;
        if let Some(days) = self.history_days {
            let before = now - i64::from(days) * DAY_MS;
            self.history.expire(before, now);
            if self.shelf.iter().any(|s| s.item.shelved_at < before) {
                self.shelf.retain(|s| s.item.shelved_at >= before);
                self.store.save_shelf(ShelfWrite::Expire(before));
            }
            for old in (self.closed_windows.iter()).filter(|c| c.closed_at < before) {
                self.store.remove_closed_window(old.closed_at);
            }
            self.closed_windows.retain(|c| c.closed_at >= before);
        }
    }

    /// The trail of tab `index` becomes a session named after it, and its tabs close (not to
    /// the shelf): "Save and close". Its pinned tabs stay.
    fn save_trail(&mut self, index: usize) {
        let root = self.root(index);
        let members: Vec<usize> = (0..self.tabs.len())
            .filter(|&i| self.root(i) == root && !self.tabs[i].pinned)
            .collect();
        self.save_tabs(&members, self.trail_name(root), true);
    }

    /// Tabs `members` (indices, in the tabs' order) become session `name`, each with its
    /// persona, its place in the tree (a parent left out makes it a root), its trail's name and
    /// its group (D137); with `close`, they close, not to the shelf. A burner's tabs are never
    /// saved (nothing of a burner reaches the disk, and it is gone after a restart anyway): they
    /// stay open, and only burners' tabs save nothing.
    fn save_tabs(&mut self, members: &[usize], name: String, close: bool) {
        let members: Vec<usize> = (members.iter().copied())
            .filter(|&i| i < self.tabs.len() && !self.in_burner(self.tabs[i].view))
            .collect();
        if members.is_empty() {
            return;
        }
        let views: Vec<ViewId> = members.iter().map(|&i| self.tabs[i].view).collect();
        let tabs = (members.iter().map(|&i| &self.tabs[i]))
            .map(|t| SavedTab {
                url: t.url.clone(),
                title: t.title.clone(),
                persona: t.persona.clone(),
                parent: t.parent.and_then(|p| views.iter().position(|&v| v == p)),
                trail: t.trail.clone(),
                group: (t.group)
                    .and_then(|g| self.groups.iter().find(|group| group.id == g))
                    .map(|g| TabGroup {
                        id: g.id as i64,
                        name: g.name.clone(),
                        colour: g.colour.into(),
                        folded: false,
                    }),
                scroll: t.scroll,
                ..SavedTab::default()
            })
            .collect();
        let session = NamedSession {
            id: self.sessions.iter().map(|s| s.id).max().unwrap_or(0) + 1,
            name,
            created: now(),
            tabs,
            summary: String::new(),
        };
        let titled: Vec<(String, String)> = (session.tabs.iter())
            .map(|t| (t.url.clone(), t.title.clone()))
            .collect();
        self.ai.summarise(session.id, &titled, &self.engine);
        self.store.save_named_session(session.clone());
        self.sessions.push(session);
        if close {
            for view in views {
                self.saving.insert(view);
                self.engine.close_view(view);
            }
        }
    }

    /// The window's tabs (but the welcome page) become a session that names how many there are;
    /// they stay open.
    fn save_window(&mut self) {
        let members: Vec<usize> = (0..self.tabs.len())
            .filter(|&i| !pages::is_page(&self.tabs[i].url, "welcome"))
            .filter(|&i| !self.in_burner(self.tabs[i].view))
            .collect();
        let name = format!("All tabs · {}", members.len());
        self.save_tabs(&members, name, false);
    }

    /// The group saved tab `saved` was in, as a group now: the one made for its saved id
    /// (`made`), else a new one, with its name and colour.
    fn saved_group(&mut self, made: &mut HashMap<i64, u64>, saved: &TabGroup) -> u64 {
        *made.entry(saved.id).or_insert_with(|| {
            self.next_group += 1;
            self.groups.push(tab_groups::Group {
                id: self.next_group,
                name: tab_groups::clean_name(&saved.name),
                colour: tab_groups::colour(&saved.colour).unwrap_or(tab_groups::COLOURS[0]),
                folded: saved.folded,
            });
            self.next_group
        })
    }

    /// Session `id`'s tabs again, at the end, the first showing: each in its persona (the
    /// showing tab's if that one is gone), in its trail and group, loading only once shown. The
    /// session stays.
    fn resume(&mut self, id: i64) {
        let Some(session) = self.sessions.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let first = self.tabs.len();
        self.lazy_tabs(session.tabs);
        if self.tabs.len() > first {
            self.tidy_groups();
            self.select(first);
        }
    }

    /// Moment `id` happened on tab `view` at `url`: with AI on, Forge's offer (D107); where the
    /// page can be rebuilt, Reforge's (D109); with AI off, the hint (D106), unless the user said
    /// "Don't show again". Never in a burner's tab.
    fn hint(&mut self, id: &'static str, view: ViewId, url: &str) {
        let burner = self.in_burner(view);
        let forge = self.ai.on() && !burner;
        let rebuild = self.rebuildable(view, url);
        let wanted = self.ai.hint_wanted(id) && !burner;
        self.hints.offer(id, view, url, forge, rebuild, wanted);
    }

    /// Forge starts on the showing tab, unless a run is under way: its page's HTML is read
    /// first. A click replaces Upkeep's re-ask (D105).
    fn start_forge(&mut self) -> Value {
        match self.tabs.get(self.active) {
            Some(tab) => self.forge_on(tab.view, false),
            None => json!({ "error": "no tab" }),
        }
    }

    /// Upkeep's re-ask (D105): on a page of a site whose AI fix stopped working, Forge runs
    /// without a click, once a site in a run, when the user switched it on and the page may go
    /// where AI work goes (`Ai::may_reask`). Fixes only: a rebuild is made when the user asks
    /// for one, and a drifted extractor is written again then (D97).
    fn upkeep_reask(&mut self, view: ViewId, site: &str) {
        let fixes = (self.recipes.in_use(site, Origin::Forge))
            .is_some_and(|r| !r.filters.is_empty() || !r.steps.is_empty());
        let idle = self.forge.as_ref().is_none_or(|f| f.done);
        if !(fixes && idle && self.ai.may_reask() && self.recipes.is_drifted(site))
            || !self.reasked.insert(site.to_owned())
        {
            return;
        }
        log::info!("Upkeep: asking the AI to fix {site} again");
        self.forge_on(view, true);
    }

    /// Forge starts on tab `view`; `background`: Upkeep's, nobody clicked.
    fn forge_on(&mut self, view: ViewId, background: bool) -> Value {
        if !self.ai.on() {
            return json!({ "error": "AI is off" });
        }
        if self
            .forge
            .as_ref()
            .is_some_and(|f| !f.done && !f.background)
        {
            return json!({ "error": "the AI is already writing a fix" });
        }
        let Some(tab) = self.tab_ref(view) else {
            return json!({ "error": "no tab" });
        };
        if self.in_burner(tab.view) {
            return json!({ "error": "not in a burner tab" });
        }
        let Some(site) = (tab.url.starts_with("http"))
            .then(|| renegade_shield::site(&tab.url))
            .flatten()
        else {
            return json!({ "error": "not a web page" });
        };
        let text = tab.text;
        let capture = self.engine.page_source(view);
        let mut forge = Forge::new(view, site, text, capture);
        forge.background = background;
        if background {
            forge.status = "The site's fix stopped working; the AI is fixing it again…".into();
        }
        self.forge = Some(forge);
        self.changed();
        json!({ "ok": true })
    }

    /// The page's HTML arrived: the snapshot is made and the first round asked.
    fn forge_captured(&mut self, html: &str) {
        let Some(forge) = self.forge.as_ref() else {
            return;
        };
        if forge.rebuild.is_some() {
            return self.reforge_captured(html);
        }
        let (view, site) = (forge.view, forge.site.clone());
        // Access controls are never worked around (D179): no fix is written from a page whose
        // content is for subscribers or signed-in users.
        if renegade_recipes::restricted(html) {
            if let Some(forge) = self.forge.as_mut() {
                forge.end(RESTRICTED_STATUS.into());
            }
            self.changed();
            return self.check_judged(view);
        }
        let tab = self.tab_ref(view);
        let players = &self.recipes.limits().players;
        // A drifted site whose extractor no longer takes this page: the new fix drops it, and
        // the next Rebuild writes another (D97, D107).
        let stale = (self.recipes.in_use(&site, Origin::Forge))
            .and_then(|r| r.reforge.as_ref())
            .filter(|_| self.recipes.is_drifted(&site))
            .zip(tab)
            .is_some_and(|(x, tab)| renegade_recipes::extract(html, &tab.url, x, players).is_err());
        let requests = tab.map(|t| t.requests.as_slice());
        let snapshot = forge::snapshot(html, requests.unwrap_or_default());
        let Some(forge) = self.forge.as_mut() else {
            return;
        };
        forge.capture = None;
        forge.keep_extractor = !stale;
        forge.snapshot = snapshot;
        self.forge_ask();
        // Upkeep's hidden view has given what Forge needed (D148).
        self.check_judged(view);
    }

    /// The next round asked, or the run given up after the last.
    fn forge_ask(&mut self) {
        let Some(forge) = self.forge.as_mut() else {
            return;
        };
        if forge.round >= forge::ROUNDS {
            let site = forge.site.clone();
            // A fix that cannot be found is when Reforge is offered (layer 5, D97); the
            // Rebuild button is beside it.
            let offer = match forge.rebuild {
                Some(_) => "",
                None => " This site can't be cleaned. Rebuild it without the ads?",
            };
            forge.end(format!(
                "No fix found for {site} after {} tries.{offer}",
                forge::ROUNDS
            ));
            return;
        }
        forge.round += 1;
        let job = forge.job();
        let round = forge.round;
        let handle = self.ai.submit(job, &self.engine);
        let Some(forge) = self.forge.as_mut() else {
            return;
        };
        match handle {
            Some(handle) => {
                forge.asking = Some(handle);
                forge.status = match round {
                    1 => "The AI is studying the page…".into(),
                    n => format!("The AI is trying again ({n} of {})…", forge::ROUNDS),
                };
            }
            None => forge.end("The AI could not be reached.".into()),
        }
    }

    /// The model answered: its recipe, made with `from_model` (only fixes; Renegade stamps the
    /// rest, D81), is saved and tried on a reload; a refused one is the next round's feedback.
    fn forge_woken(&mut self) {
        let Some(forge) = self.forge.as_mut() else {
            return;
        };
        let Some(answer) = forge.asking.as_ref().and_then(|h| h.try_answer()) else {
            return;
        };
        forge.asking = None;
        let (view, site, text) = (forge.view, forge.site.clone(), forge.text);
        // A background run's trial is the site's next page: it needs its tab no longer (D148).
        if !forge.background && !self.tabs.iter().any(|t| t.view == view) {
            forge.end("The tab was closed.".into());
            return self.changed();
        };
        let reply = match answer {
            Ok(renegade_ai::Output::Chat(reply)) => reply.text,
            Ok(_) => return forge.end("The AI answered something else.".into()),
            Err(renegade_ai::Error::NeedsConsent(_)) => {
                forge.end(
                    "To let a cloud AI read pages, allow page snapshots in Settings › AI.".into(),
                );
                return self.changed();
            }
            Err(e) => {
                forge.end(format!("The AI could not answer: {e}."));
                return self.changed();
            }
        };
        if forge.rebuild.is_some() {
            return self.reforge_answered(&reply);
        }
        let today = &logfile::utc_now()[..10];
        let version = self.recipes.next_version(&site, Origin::Forge);
        let made =
            renegade_recipes::from_model(&reply, &site, version, today, self.recipes.limits());
        let mut recipe = match made {
            Ok(recipe) => recipe,
            Err(e) => {
                log::info!("Forge: the model's answer was refused: {e}");
                forge.feedback.push(format!("your answer was refused: {e}"));
                self.forge_ask();
                return self.changed();
            }
        };
        let previous = (self.recipes.in_use(&site, Origin::Forge)).filter(|_| forge.keep_extractor);
        forge::keep_extractor(&mut recipe, previous);
        recipe.fingerprint = renegade_recipes::fingerprint(&recipe);
        let id = self.recipes.save(&self.store, recipe);
        self.recipes.apply(&self.lists.shield);
        let after = self.page_starts;
        self.trials.insert(
            site,
            Trial {
                id: id.clone(),
                text,
                after,
            },
        );
        if let Some(forge) = self.forge.as_mut() {
            forge.trial = Some(id);
            if forge.background {
                // Nobody asked: the page is not reloaded under the user; the site's next page
                // is the trial.
                forge.status = "The AI's new fix is tried on the site's next page.".into();
                return self.changed();
            }
            forge.status = "Trying the AI's fix…".into();
        }
        self.engine.nav(view, Nav::ReloadFresh);
        self.changed();
    }

    /// The verifier judged Forge's recipe `id`: kept, or (`why` the failure) taken back already
    /// and told to the next round.
    fn forge_judged(&mut self, id: &str, why: String) {
        let Some(forge) = self
            .forge
            .as_mut()
            .filter(|f| f.trial.as_deref() == Some(id))
        else {
            return;
        };
        forge.trial = None;
        if why.is_empty() {
            let site = forge.site.clone();
            let said = format!(
                "Fixed: the AI's fix for {site} is saved (Settings › Shield › Site fixes)."
            );
            forge.end(said);
            return;
        }
        log::info!("Forge: {id} failed its trial: {why}");
        forge.feedback.push(format!("tried on the page, {why}"));
        self.forge_ask();
    }

    /// Whether the showing page can be rebuilt.
    fn can_rebuild(&self) -> bool {
        (self.tabs.get(self.active)).is_some_and(|tab| self.rebuildable(tab.view, &tab.url))
    }

    /// Whether page `url` in tab `view` can be rebuilt: a web page outside a burner, with AI on
    /// or an extractor for it already.
    fn rebuildable(&self, view: ViewId, url: &str) -> bool {
        let site = (url.starts_with("http"))
            .then(|| renegade_shield::site(url))
            .flatten();
        site.is_some_and(|site| {
            !self.in_burner(view) && (self.ai.on() || self.recipes.extractor(&site, url).is_some())
        })
    }

    /// Reforge starts on the showing tab (D96): its page's HTML is read, then rebuilt with the
    /// site's extractor, or with one the AI writes. Never in a burner's tab: the extractor would
    /// name the site on disk, and the page would go to a model.
    fn start_reforge(&mut self) -> Value {
        if self.forge.as_ref().is_some_and(|f| !f.done) {
            return json!({ "error": "the AI is already at work" });
        }
        if !self.can_rebuild() {
            return json!({ "error": "this page cannot be rebuilt" });
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return json!({ "error": "no tab" });
        };
        let site = renegade_shield::site(&tab.url).unwrap_or_default();
        let (view, url) = (tab.view, tab.url.clone());
        let capture = self.engine.page_source(view);
        self.forge = Some(Forge::rebuilding(view, site, url, capture, true));
        self.changed();
        json!({ "ok": true })
    }

    /// Tab `view` goes to `url`: from a rebuilt page, to a page the site's extractor takes (a
    /// link in it, not "Show original"), it is marked to be rebuilt once loaded (D97); anything
    /// else from a rebuilt page unmarks it.
    // ponytail: the original page shows while it loads, then the rebuild replaces it; a hidden
    // view (D96) would show only the rebuild.
    fn follow_out_of_rebuilt(&mut self, view: ViewId, url: &str, burner: bool) {
        let from = (self.tabs.iter().find(|t| t.view == view))
            .and_then(|t| t.url.strip_prefix("renegade://reforge/"))
            .and_then(|rest| rest.split_once("?from="))
            .map(|(_, from)| crate::address::percent_decode(from));
        let Some(from) = from else {
            return;
        };
        let site = (url.starts_with("http") && url != from && !burner)
            .then(|| renegade_shield::site(url))
            .flatten();
        if site.is_some_and(|site| self.recipes.extractor(&site, url).is_some()) {
            self.following.insert(view);
        } else {
            self.following.remove(&view);
        }
    }

    /// The page a link out of a rebuilt page led to has loaded: rebuilt with the site's
    /// extractor, never by asking the model (the user clicked a link, not Rebuild). Not while
    /// the AI is at work, not in a burner, and not if the tab has gone elsewhere.
    fn rebuild_followed(&mut self, view: ViewId) {
        if self.forge.as_ref().is_some_and(|f| !f.done) || self.in_burner(view) {
            return;
        }
        let Some(url) = (self.tabs.iter().find(|t| t.view == view)).map(|t| t.url.clone()) else {
            return;
        };
        let site = (url.starts_with("http"))
            .then(|| renegade_shield::site(&url))
            .flatten()
            .filter(|site| self.recipes.extractor(site, &url).is_some());
        let Some(site) = site else {
            return;
        };
        let capture = self.engine.page_source(view);
        self.forge = Some(Forge::rebuilding(view, site, url, capture, false));
        self.changed();
    }

    /// The page to rebuild arrived: the site's extractor rebuilds it, or the AI is asked for one
    /// (also when the one there no longer fits the page).
    fn reforge_captured(&mut self, html: &str) {
        let Some(forge) = self.forge.as_mut() else {
            return;
        };
        forge.capture = None;
        let (site, view) = (forge.site.clone(), forge.view);
        let Some(rebuild) = forge.rebuild.as_mut() else {
            return;
        };
        // Never rebuilt, by a kept extractor or a new one (D179).
        if renegade_recipes::restricted(html) {
            forge.end(RESTRICTED_STATUS.into());
            return self.changed();
        }
        rebuild.html = html.to_owned();
        let (url, ask) = (rebuild.url.clone(), rebuild.ask);
        if let Some(extractor) = self.recipes.extractor(&site, &url) {
            match renegade_recipes::extract(html, &url, &extractor, &self.recipes.limits().players)
            {
                Ok(page) => {
                    self.show_rebuilt(view, &page);
                    if let Some(forge) = self.forge.as_mut() {
                        forge.end(format!("Rebuilt with the fix for {site}."));
                    }
                    return;
                }
                Err(why) => {
                    log::info!("Reforge: the extractor for {site} failed: {why}");
                    forge
                        .feedback
                        .push(format!("the extractor kept for the site failed: {why}"));
                }
            }
        }
        if !ask {
            forge.end("This page doesn't fit the site's rebuild: it shows as it is.".into());
            return;
        }
        if !self.ai.on() {
            forge.end("This page no longer fits the site's rebuild, and AI is off.".into());
            return;
        }
        forge.snapshot = forge::outline(html);
        self.forge_ask();
    }

    /// The model's extractor: kept only if it rebuilds the page Forge read (its trial), else
    /// the reason is the next round's feedback.
    fn reforge_answered(&mut self, reply: &str) {
        let Some(forge) = self.forge.as_mut() else {
            return;
        };
        let (site, view) = (forge.site.clone(), forge.view);
        let Some(url) = forge.rebuild.as_ref().map(|r| r.url.clone()) else {
            return;
        };
        let today = &logfile::utc_now()[..10];
        let version = self.recipes.next_version(&site, Origin::Forge);
        let limits = self.recipes.limits();
        let made = renegade_recipes::from_model(reply, &site, version, today, limits)
            .map_err(|e| e.to_string())
            .and_then(|r| forge::extractor(r, self.recipes.in_use(&site, Origin::Forge)));
        let page_html = (forge.rebuild.as_ref()).map_or("", |r| r.html.as_str());
        let made = made.and_then(|recipe| {
            let reforge = recipe
                .reforge
                .as_ref()
                .ok_or_else(|| "no extractor".to_owned())?;
            let page = renegade_recipes::extract(page_html, &url, reforge, &limits.players)?;
            Ok((recipe, page))
        });
        match made {
            Ok((mut recipe, page)) => {
                recipe.fingerprint = renegade_recipes::fingerprint(&recipe);
                self.recipes.save(&self.store, recipe);
                self.show_rebuilt(view, &page);
                if let Some(forge) = self.forge.as_mut() {
                    forge.end(format!(
                        "Rebuilt: the AI's rebuild for {site} is saved (Settings › Shield › Site fixes)."
                    ));
                }
            }
            Err(why) => {
                log::info!("Reforge: the model's extractor failed: {why}");
                forge
                    .feedback
                    .push(format!("your answer did not work: {why}"));
                self.forge_ask();
            }
        }
        self.changed();
    }

    /// Shows `page` in tab `view` at `renegade://reforge/<token>?from=<its address>`: the token
    /// unguessable, so no other tab finds it; the address so that a rebuilt view gone (after a
    /// restart) can still offer the original.
    fn show_rebuilt(&mut self, view: ViewId, page: &renegade_recipes::Rebuilt) {
        let mut bytes = [0u8; 16];
        if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes).is_err() {
            return log::warn!("Reforge: no random token");
        }
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let from = crate::address::percent_encode(&page.url);
        let kept = self.reforged.iter().filter(|r| r.0 == view).count();
        if let Some(oldest) = (kept >= REBUILT_KEPT)
            .then(|| self.reforged.iter().position(|r| r.0 == view))
            .flatten()
        {
            self.reforged.remove(oldest);
        }
        self.reforged
            .push((view, token.clone(), renegade_recipes::render(page)));
        let address = format!("renegade://reforge/{token}?from={from}");
        self.engine.navigate(view, &address);
    }

    /// The page at a `renegade://reforge` address: the rebuilt page, with its own CSP (no
    /// script); or, once gone, a line and the original's link.
    fn reforged_page(&self, url: &str) -> PageResponse {
        let token = pages::split(url).map_or("", |(_, path)| path.trim_start_matches('/'));
        let html = match self.reforged.iter().find(|r| r.1 == token) {
            Some(r) => r.2.clone(),
            None => {
                let from = (url.split_once("?from="))
                    .map(|(_, f)| crate::address::percent_decode(f))
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
                let page = renegade_recipes::Rebuilt {
                    layout: renegade_recipes::Layout::Generic,
                    url: from.unwrap_or_default(),
                    title: "This rebuilt view is gone".into(),
                    byline: None,
                    date: None,
                    body: Vec::new(),
                    media: Vec::new(),
                    next: None,
                    nav: Vec::new(),
                };
                renegade_recipes::render(&page)
            }
        };
        PageResponse {
            csp: Some(pages::REFORGE_CSP),
            ..pages::ok("text/html", html.into_bytes())
        }
    }

    /// The tabs as triage sees them; with AI, by topic too (a burner's tab has none), each
    /// topic with the name the model gave it, if it has.
    // ponytail: the topics are worked out again at each state the shell is sent while the sheet
    // shows, about a millisecond for sixty tabs; kept between changes if that shows.
    fn proposals(&self) -> Vec<triage::Proposal> {
        let urls: Vec<&str> = (self.tabs.iter())
            .map(|t| if self.in_burner(t.view) { "" } else { &t.url })
            .collect();
        let topics = self.ai.topics(&urls);
        let seen: Vec<triage::Seen> = (self.tabs.iter().enumerate())
            .map(|(i, t)| triage::Seen {
                view: t.view.0,
                url: t.url.clone(),
                persona: t.persona.clone(),
                viewed: t.viewed,
                pinned: t.pinned,
                active: i == self.active,
                burner: self.in_burner(t.view),
                root: self.tabs[self.root(i)].view.0,
                group: t.group,
                place: (self.history.place_name(&t.url)).or_else(|| renegade_shield::site(&t.url)),
                topic: topics[i],
            })
            .collect();
        let mut proposals = triage::propose(&seen, now(), 7, self.stale_days, !self.history_off);
        for proposal in &mut proposals {
            if let triage::Proposal::Topic { name, views } = proposal {
                *name = self.ai.topic_name(&self.titled(views));
            }
        }
        proposals
    }

    /// These tabs' addresses and titles, in the tabs' order.
    fn titled(&self, views: &[u64]) -> Vec<(String, String)> {
        (self.tabs.iter())
            .filter(|t| views.contains(&t.view.0))
            .map(|t| (t.url.clone(), t.title.clone()))
            .collect()
    }

    /// With AI, while the triage sheet shows: the tabs' vectors asked for (no burner's), and
    /// a name for each topic proposed.
    fn triage_ai(&mut self) {
        if !self.triage_shows(&self.proposals()) || self.ai.embed_model().is_none() {
            return;
        }
        let tabs: Vec<(String, String)> = (self.tabs.iter())
            .filter(|t| !self.in_burner(t.view))
            .map(|t| (t.url.clone(), t.title.clone()))
            .collect();
        self.ai.embed_tabs(&tabs, &self.engine);
        for proposal in self.proposals() {
            if let triage::Proposal::Topic { name: None, views } = proposal {
                let tabs = self.titled(&views);
                self.ai.name_topic(&tabs, &self.engine);
            }
        }
    }

    /// Whether the sheet shows: when asked, or by itself from the threshold while it has a
    /// proposal not put away.
    fn triage_shows(&self, proposals: &[triage::Proposal]) -> bool {
        self.triage_asked
            || (self.tabs.len() >= triage::THRESHOLD
                && proposals
                    .iter()
                    .any(|p| !self.triage_dismissed.contains(&p.key())))
    }

    /// The sheet: shown from the threshold or when asked, its proposals, and what can be taken
    /// back.
    fn triage_json(&self) -> Value {
        let all = self.proposals();
        let undo = self.triage_undo.as_ref().map(|(text, _)| text);
        if !self.triage_shows(&all) && undo.is_none() {
            return Value::Null;
        }
        let proposals: Vec<Value> = (all.iter())
            .map(|p| json!({ "key": p.key(), "text": p.text() }))
            .collect();
        json!({ "proposals": proposals, "undo": undo })
    }

    /// A proposal applied, with its undo kept.
    fn apply(&mut self, proposal: triage::Proposal) {
        let text = proposal.text();
        let position = |s: &Self, view: u64| s.tabs.iter().position(|t| t.view.0 == view);
        let undo = match proposal {
            triage::Proposal::Duplicates(views) => {
                let mut closed = Vec::new();
                for view in views {
                    let Some(i) = position(self, view) else {
                        continue;
                    };
                    let t = &self.tabs[i];
                    closed.push((t.url.clone(), t.title.clone(), t.persona.clone(), t.parent));
                    self.saving.insert(t.view);
                    self.engine.close_view(t.view);
                }
                Undo::Reopen(closed)
            }
            triage::Proposal::Stale { views, .. } => {
                for &view in &views {
                    self.engine.close_view(ViewId(view));
                }
                Undo::Unshelve(views.into_iter().map(ViewId).collect())
            }
            // Tabs of one place or topic: a group, named after the place or the topic.
            triage::Proposal::Group { views, place: name } => self.regroup(&views, Some(name)),
            triage::Proposal::Topic { views, name } => self.regroup(&views, name),
            triage::Proposal::Save { root, .. } => {
                let before = self.sessions.len();
                if let Some(i) = position(self, root) {
                    self.save_trail(i);
                }
                match self.sessions.get(before) {
                    Some(saved) => Undo::Unsave(saved.id),
                    None => return,
                }
            }
        };
        self.triage_undo = Some((text, undo));
    }

    /// Triage's group of `views`, with the undo.
    fn regroup(&mut self, views: &[u64], name: Option<String>) -> Undo {
        let undo = Undo::Regroup {
            order: self.tabs.iter().map(|t| t.view).collect(),
            parents: self.tabs.iter().map(|t| (t.view, t.parent)).collect(),
            in_groups: self.tabs.iter().map(|t| (t.view, t.group)).collect(),
            groups: self.groups.clone(),
        };
        let views: Vec<ViewId> = views.iter().copied().map(ViewId).collect();
        self.group_tabs(&views, name);
        undo
    }

    /// The proposal applied last, taken back.
    fn undo_triage(&mut self) {
        let Some((_, undo)) = self.triage_undo.take() else {
            return;
        };
        match undo {
            Undo::Reopen(tabs) => {
                for (url, title, persona, parent) in tabs {
                    let persona = self.known_persona(&persona);
                    self.add_titled_tab(url, title, persona);
                    let open = |p: &ViewId| self.tabs.iter().any(|t| t.view == *p);
                    let parent = parent.filter(open);
                    if let Some(tab) = self.tabs.last_mut() {
                        tab.parent = parent;
                    }
                }
            }
            Undo::Unshelve(views) => {
                let ids: Vec<i64> = (self.shelf.iter())
                    .filter(|s| s.view.is_some_and(|v| views.contains(&v)))
                    .map(|s| s.item.id)
                    .collect();
                for id in ids {
                    self.unshelve(id);
                }
            }
            Undo::Regroup {
                order,
                parents,
                in_groups,
                groups,
            } => {
                let showing = self.active_view();
                let rank = |v: ViewId| order.iter().position(|&o| o == v).unwrap_or(usize::MAX);
                self.tabs.sort_by_key(|t| rank(t.view));
                for tab in &mut self.tabs {
                    if let Some((_, parent)) = parents.iter().find(|(v, _)| *v == tab.view) {
                        tab.parent = *parent;
                    }
                    if let Some((_, group)) = in_groups.iter().find(|(v, _)| *v == tab.view) {
                        tab.group = *group;
                    }
                }
                self.groups = groups;
                self.active =
                    (showing.and_then(|v| self.tabs.iter().position(|t| t.view == v))).unwrap_or(0);
            }
            Undo::Unsave(id) => {
                self.resume(id);
                self.sessions.retain(|s| s.id != id);
                self.store.delete_named_session(id);
            }
        }
    }

    /// Where a peek goes: over the page area, inset, so the tab under it shows around it.
    fn peek_bounds(&self) -> Rect {
        let c = self.content;
        let (dx, dy) = (c.width / 12, c.height / 16);
        Rect {
            x: c.x + dx,
            y: c.y + dy,
            width: c.width - 2 * dx,
            height: c.height - 2 * dy,
        }
    }

    /// `url`, from a Shift+click in `opener`, in a peek over the showing tab, in the opener's
    /// persona; a peek already open goes.
    fn open_peek(&mut self, opener: ViewId, url: String) {
        self.close_peek(false);
        let persona = match self.tabs.iter().find(|t| t.view == opener) {
            Some(tab) => tab.persona.clone(),
            None => self.current_persona(),
        };
        let tab = self.make_tab(url, String::new(), persona);
        let view = tab.view;
        self.peek = Some(Box::new(Peek { tab, opener }));
        self.engine.set_bounds(view, self.peek_bounds());
        self.engine.set_visible(view, true);
        self.engine.focus(view);
    }

    /// The peek goes: closed, or (`keep`) a tab of its own, after the rest of its opener's
    /// trail, showing.
    fn close_peek(&mut self, keep: bool) {
        let Some(peek) = self.peek.take() else {
            return;
        };
        if !keep {
            self.engine.close_view(peek.tab.view);
            if let Some(active) = self.active_view() {
                self.engine.focus(active);
            }
            return;
        }
        let Peek { mut tab, opener } = *peek;
        tab.next_kind = Some(Kind::Chosen);
        let from = self.tabs.iter().position(|t| t.view == opener);
        let index = match from.filter(|&i| !self.tabs[i].pinned) {
            Some(from) => {
                tab.parent = Some(opener);
                self.child_slot(from)
            }
            None => self.tabs.len(),
        };
        let view = tab.view;
        self.insert_tab(index, tab);
        self.engine.set_bounds(view, self.bounds_of(view));
        self.select(index);
    }

    /// The open tab of `persona` at `url` (fragments aside), for a web page.
    fn open_at(&self, url: &str, persona: &str) -> Option<ViewId> {
        let bare = |u: &str| u.split('#').next().unwrap_or(u).to_owned();
        let web = url.starts_with("https://") || url.starts_with("http://");
        let wanted = bare(url);
        let same = |t: &&Tab| t.persona == persona && bare(&t.url) == wanted;
        web.then(|| self.tabs.iter().find(same).map(|t| t.view))
            .flatten()
    }

    /// A tab opened from `opener` at `url`, as `persona`: its child, after the rest of the
    /// opener's trail (a pinned tab's starts a trail of its own), shown unless `background`.
    fn open_from(&mut self, opener: ViewId, url: String, persona: String, background: bool) {
        let mut tab = self.make_tab(url, String::new(), persona);
        let from = self.tabs.iter().position(|t| t.view == opener);
        let index = match from.filter(|&i| !self.tabs[i].pinned) {
            Some(from) => {
                tab.parent = Some(opener);
                self.child_slot(from)
            }
            None => self.tabs.len(),
        };
        self.insert_tab(index, tab);
        if !background {
            self.select(index);
        }
    }

    /// Tab `index` has not been viewed for the stale days: dimmed in the sidebar. Never the one
    /// showing.
    fn is_stale(&self, index: usize, now: i64) -> bool {
        let days = i64::from(self.stale_days);
        index != self.active && now - self.tabs[index].viewed > days * DAY_MS
    }

    /// Tabs not viewed for the shelving days go to the shelf, closed (Tabs age, "Shelved"). Not
    /// the showing tab, a pinned one, or one the shelf would not keep (a burner's, any while the
    /// history is off, a page that is not a web page): those stay open.
    fn shelve_old_tabs(&mut self) {
        let (Some(days), false) = (self.shelve_days, self.history_off) else {
            return;
        };
        let now = now();
        let old: Vec<ViewId> = (self.tabs.iter().enumerate())
            .filter(|(i, t)| *i != self.active && !t.pinned && t.moving_to.is_none())
            .filter(|(_, t)| now - t.viewed > i64::from(days) * DAY_MS)
            .filter(|(_, t)| t.url.starts_with("https://") || t.url.starts_with("http://"))
            .filter(|(_, t)| !self.in_burner(t.view))
            .map(|(_, t)| t.view)
            .collect();
        for view in old {
            // `closed` shelves it once its view is gone.
            self.engine.close_view(view);
        }
    }

    /// Tab `index`, closing, goes to the shelf: a web page the user closed, unless the history
    /// is off or the tab is a burner's (nothing of those is kept): its address, title, persona,
    /// trail and scroll position (D147); back and forward never (CEF cannot give a new tab a
    /// history, D51).
    fn shelve(&mut self, index: usize) {
        let tab = &self.tabs[index];
        if self.saving.remove(&tab.view) {
            return;
        }
        let web = tab.url.starts_with("https://") || tab.url.starts_with("http://");
        if self.closing || self.history_off || !web || self.in_burner(tab.view) {
            return;
        }
        // Its window is closing: it goes with the window, to the recently closed (D167).
        if self.closing_window.is_some() {
            return;
        }
        let in_trail = tab.parent.is_some() || self.tabs.iter().any(|t| t.parent == Some(tab.view));
        let trail = in_trail.then(|| self.trail_name(self.root(index)));
        let id = self.shelf.iter().map(|s| s.item.id).max().unwrap_or(0) + 1;
        let item = ShelfItem {
            id,
            url: tab.url.clone(),
            title: tab.title.clone(),
            persona: tab.persona.clone(),
            trail,
            shelved_at: now(),
            scroll: tab.scroll,
        };
        let (parent, view) = (tab.parent, Some(tab.view));
        self.store.save_shelf(ShelfWrite::Add(item.clone()));
        self.shelf.push(Shelved { item, parent, view });
    }

    /// Shelf item `id` is a tab again, in its persona, showing; under the tab it was opened from
    /// when that is still open, else at the end.
    fn unshelve(&mut self, id: i64) {
        let Some(at) = self.shelf.iter().position(|s| s.item.id == id) else {
            return;
        };
        let Shelved { item, parent, .. } = self.shelf.remove(at);
        self.store.save_shelf(ShelfWrite::Remove(id));
        let persona = match self
            .personas
            .iter()
            .any(|p| p.id == item.persona && !p.burner)
        {
            true => item.persona,
            false => self.current_persona(),
        };
        let back = scroll_back(&item.url, item.scroll);
        let mut tab = self.make_tab(item.url, item.title, persona);
        tab.next_kind = Some(Kind::Restored);
        (tab.scroll, tab.scroll_back) = (item.scroll, back);
        let from = parent.and_then(|p| self.tabs.iter().position(|t| t.view == p));
        let index = match from.filter(|&i| !self.tabs[i].pinned) {
            Some(from) => {
                tab.parent = parent;
                self.child_slot(from)
            }
            None => self.tabs.len(),
        };
        self.insert_tab(index, tab);
        self.select(index);
    }

    /// Hands the history's changes to the store.
    fn save_history(&mut self) {
        let writes = self.history.take_writes();
        if !writes.is_empty() {
            self.store.save_history(writes);
        }
    }

    /// This window's part of the session: its bounds and tabs, without the welcome page.
    fn window_session(&self) -> Session {
        let mut tabs = Vec::new();
        let mut active = 0;
        let mut saved_at: HashMap<ViewId, usize> = HashMap::new();
        for (i, tab) in self.tabs.iter().enumerate() {
            // A burner's tabs are never saved: what they showed goes with them.
            let burner = self
                .personas
                .iter()
                .any(|p| p.id == tab.persona && p.burner);
            if pages::is_page(&tab.url, "welcome") || burner {
                continue;
            }
            if i == self.active {
                active = tabs.len();
            }
            saved_at.insert(tab.view, tabs.len());
            tabs.push(SavedTab {
                url: tab.url.clone(),
                title: tab.title.clone(),
                persona: tab.persona.clone(),
                parent: tab.parent.and_then(|p| saved_at.get(&p).copied()),
                pinned: tab.pinned,
                trail: tab.trail.clone(),
                last_viewed: if i == self.active { now() } else { tab.viewed },
                group: (tab.group)
                    .and_then(|g| self.groups.iter().find(|group| group.id == g))
                    .map(|g| TabGroup {
                        id: g.id as i64,
                        name: g.name.clone(),
                        colour: g.colour.into(),
                        folded: g.folded,
                    }),
                scroll: tab.scroll,
            });
        }
        Session {
            window: self.window.map(|w| renegade_store::WindowBounds {
                x: w.x,
                y: w.y,
                width: w.width,
                height: w.height,
                maximized: w.maximized,
                screen: w.screen.map(|s| [s.x, s.y, s.width, s.height]),
                strip: Some(self.strip),
                sidebar_width: self.sidebar_width,
            }),
            tabs,
            active,
            space: self.space,
            parked: false,
        }
    }

    /// The user acts in a window while `closing`: a page cancelled the window's close, and the
    /// tabs it left are saved again. Once no tab is left the close went through: nothing to
    /// cancel, and the session saved stays the one the window had (D163).
    fn close_cancelled(&mut self) {
        if self.all_tabs().next().is_some() {
            self.closing = false;
        }
        // This window, not the last, stays: not kept as closed. ponytail: the tabs it closed
        // before the page cancelled are gone, as with the last window (D163); put them on the
        // shelf if that bites.
        self.closing_window = None;
    }

    /// Hands the session to the store when it changed. The store writes it shortly after, on its
    /// own thread.
    fn save_session(&mut self) {
        if self.closing || self.shell.is_none() {
            return;
        }
        let session = self.session();
        if self.saved.as_ref() != Some(&session) {
            self.saved = Some(session.clone());
            self.store.save_session(session);
        }
    }

    /// Sends each window's shell its state, if it changed since the last time: what one window
    /// changed (a persona, the shelf) shows in the others too.
    fn push_state(&mut self) {
        self.each_window(Self::push_window_state);
    }

    fn push_window_state(&mut self) {
        self.tidy_groups();
        self.triage_ai();
        let state = self.state_json();
        let text = state.to_string();
        if self.shell_ready && text != self.pushed {
            self.pushed = text;
            self.dispatch(state);
        }
    }

    /// Hands an event to the shell's page. JSON is a valid JavaScript expression, and
    /// serde_json escapes whatever a page title holds.
    /// The panel's page hears the same (D146).
    fn dispatch(&self, event: Value) {
        if let (true, Some(shell)) = (self.shell_ready, self.shell) {
            self.engine
                .run_script(shell, &format!("renegade.dispatch({event})"));
        }
        self.dispatch_panel(&event);
    }

    /// The address bar's list for `text`, shown under the address bar (`anchor`), or hidden when
    /// there is nothing to list. Answers the shell with the rows and the inline completion. The
    /// history's rows, then the commands `text` asks for; search suggestions, when they are on,
    /// are asked for here and added below when they come (`suggested`).
    fn suggest(&mut self, text: &str, anchor: &Value) -> Value {
        let commands = omnibox::Command::matching(text);
        // `>` asks for commands only.
        let asked = text.trim_start().starts_with('>');
        // Suggestions only for what would be searched for, never for an address.
        let search = self.engines.engine(&self.search_engine);
        let query = text.trim();
        let searched = address::resolve(text, &search.template) == Some(search.template.url(query));
        let suggest = (search.suggest.as_ref())
            .filter(|_| self.suggestions && !asked && searched)
            .map(|(template, _)| template.url(query));
        let kept = if suggest.is_some() {
            omnibox::SUGGESTIONS
        } else {
            0
        };
        let room = omnibox::ROWS.saturating_sub(commands.len() + kept);
        let list = match asked {
            true => List::default(),
            false => self.history.list(text, now(), room),
        };
        text.clone_into(&mut self.omnibox.typed);
        self.omnibox.anchor = anchor.clone();
        self.omnibox.keys = (commands.iter())
            .filter_map(|c| c.shortcut())
            .filter_map(|name| Some((name, self.key_of(name)?)))
            .collect();
        // A row per persona is labelled with the account it is signed in as there, or the
        // persona's name.
        self.omnibox.labels = (list.items.iter())
            .filter_map(|item| match item {
                Item {
                    destination,
                    persona: Some(persona),
                    ..
                } => {
                    let site = self.history.destinations()[*destination].site.clone();
                    let label = (self.accounts.get(&(persona.clone(), site)).cloned())
                        .or_else(|| {
                            self.personas
                                .iter()
                                .find(|p| &p.id == persona)
                                .map(|p| p.label.clone())
                        })
                        .unwrap_or_else(|| persona.clone());
                    Some((persona.clone(), label))
                }
                _ => None,
            })
            .collect();
        let room = room.saturating_sub(list.items.len());
        let marked = self.bookmarks_matching(text, room);
        let room = room.saturating_sub(marked.len());
        let shelved = self.shelved_matching(text, room);
        let shelved: Vec<Row> = marked.into_iter().chain(shelved).collect();
        let room = room.saturating_sub(shelved.len());
        let shelved = shelved
            .into_iter()
            .chain(self.sessions_matching(text, room));
        let rows = list.items.into_iter().map(Row::Item).chain(shelved);
        self.omnibox.items = rows.chain(commands.into_iter().map(Row::Command)).collect();
        self.omnibox.selected = None;
        if self.omnibox.items.is_empty() {
            self.hide_list();
        }
        // ponytail: a request a keystroke, the last one's answer shown; a pause before asking
        // if the search engine minds.
        self.omnibox.asking = suggest.map(|url| self.engine.fetch(&url));
        let burner = self.active_view().is_some_and(|v| self.in_burner(v));
        self.ai.typed(text, burner, &self.history, &self.engine);
        if self.omnibox.items.is_empty() {
            return json!({ "rows": [], "inline": null });
        }
        self.show_list();
        let rows = self.omnibox.rows();
        self.dispatch_list(&rows);
        json!({ "rows": rows["rows"], "inline": list.inline })
    }

    /// The list's window, placed under the address bar and shown.
    fn show_list(&mut self) {
        self.logins.list_gone();
        let rect = self.omnibox.rect(&self.omnibox.anchor);
        self.show_popup(rect);
    }

    /// The list's window, made the first time, placed at `rect` and shown: the address bar's
    /// list, or the vault's.
    fn show_popup(&mut self, rect: Rect) {
        let popup = match self.omnibox.popup {
            Some(popup) => popup,
            None => {
                let shell = self.shell.unwrap_or_default();
                let popup = self.engine.create_popup(shell, omnibox::LIST_URL);
                self.omnibox.popup = Some(popup);
                popup
            }
        };
        self.engine.set_bounds(popup, rect);
        if !self.omnibox.visible {
            self.engine.set_visible(popup, true);
            self.omnibox.visible = true;
        }
    }

    /// Fetch `id` was the search suggestions asked for what is typed now: they go below the
    /// other rows, plain completions only (`renegade_shield::sponsored`). False for any other
    /// fetch.
    fn suggested(&mut self, id: u64, result: &Result<Vec<u8>, String>) -> bool {
        if self.omnibox.asking != Some(id) {
            return false;
        }
        self.omnibox.asking = None;
        let search = self.engines.engine(&self.search_engine);
        let (Ok(body), Some((_, suggest))) = (result, &search.suggest) else {
            return true;
        };
        let typed = self.omnibox.typed.trim().to_lowercase();
        let room = omnibox::ROWS.saturating_sub(self.omnibox.items.len());
        let markers = &self.engines.markers;
        let completions = renegade_shield::sponsored::plain_completions(suggest, markers, body);
        let found: Vec<Row> = (completions.into_iter())
            .filter(|text| text.to_lowercase() != typed)
            .take(room.min(omnibox::SUGGESTIONS))
            .map(Row::Search)
            .collect();
        if found.is_empty() {
            return true;
        }
        self.omnibox.items.extend(found);
        self.show_list();
        let rows = self.omnibox.rows();
        self.dispatch_list(&rows);
        let count = self.omnibox.items.len();
        self.dispatch(json!({ "type": "listRows", "count": count }));
        true
    }

    /// The AI's queue has answers: saved sessions' summaries kept, triage's proposals sent
    /// again, and the history's pages near what is typed below the other rows, as "From your
    /// history" (docs/specs/tabs-and-omnibox.md, Semantic recall).
    fn ai_woken(&mut self) {
        self.forge_woken();
        let woke = self.ai.woken(&self.history, &self.engine, &self.store);
        for (id, summary) in &woke.summaries {
            if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *id) {
                session.summary.clone_from(summary);
                self.store.summarise_session(*id, summary);
            }
        }
        // The activity indicator may have changed with any answer or start.
        self.push_state();
        let Some((typed, found)) = woke.recalled else {
            return;
        };
        if typed != self.omnibox.typed.trim() {
            return;
        }
        let room = omnibox::ROWS.saturating_sub(self.omnibox.items.len());
        let shown: HashSet<String> = (self.omnibox.items.iter())
            .filter_map(|row| match row {
                Row::Item(Item { url, .. }) | Row::Bookmark { url, .. } => Some(url.clone()),
                _ => None,
            })
            .collect();
        let found: Vec<Row> = (found.into_iter())
            .filter(|(url, _)| !shown.contains(url))
            .map(|(url, title)| Row::Recall { url, title })
            .take(room)
            .collect();
        if found.is_empty() {
            return;
        }
        self.omnibox.items.extend(found);
        self.show_list();
        let rows = self.omnibox.rows();
        self.dispatch_list(&rows);
        let count = self.omnibox.items.len();
        self.dispatch(json!({ "type": "listRows", "count": count }));
    }

    /// The list goes. Its rows stay until the next ones or a pick, the vault's too: a click on
    /// a row may come after the address bar, or the page's field, has heard that it lost the
    /// keyboard, and a click on the list deactivates the window (D115).
    fn hide_list(&mut self) {
        self.omnibox.selected = None;
        self.omnibox.asking = None;
        if let (true, Some(popup)) = (self.omnibox.visible, self.omnibox.popup) {
            self.engine.set_visible(popup, false);
        }
        self.omnibox.visible = false;
    }

    /// Row `index` was picked: the showing tab goes to its destination, and the history learns
    /// what the typed text meant.
    fn pick(&mut self, index: usize) {
        let Some(item) = self.omnibox.items.get(index).cloned() else {
            return;
        };
        let shown: Vec<usize> = (self.omnibox.items.iter())
            .filter_map(|row| match row {
                Row::Item(Item { destination, .. }) => Some(*destination),
                _ => None,
            })
            .collect();
        let typed = std::mem::take(&mut self.omnibox.typed);
        self.omnibox.items.clear();
        self.hide_list();
        match item {
            Row::Item(Item {
                destination,
                url,
                persona,
                ..
            }) => {
                self.history.picked(&typed, &shown, destination, now());
                // A row of another persona than the showing tab's opens in a tab of its own.
                let current = self.tabs.get(self.active).map(|t| t.persona.clone());
                if let Some(persona) = persona.filter(|p| Some(p) != current.as_ref()) {
                    self.add_titled_tab(url, String::new(), persona);
                    if let Some(new) = self.tabs.last_mut() {
                        new.next_kind = Some(Kind::Chosen);
                    }
                    self.select(self.tabs.len() - 1);
                } else if let Some(active) = self.active_view() {
                    if let Some(tab) = self.tab_mut(active) {
                        tab.next_kind = Some(Kind::Chosen);
                    }
                    self.user_navigates(active);
                    self.engine.navigate(active, &url);
                    self.engine.focus(active);
                }
            }
            Row::Command(command) => self.run_command(command),
            Row::Shelved { id, .. } => self.unshelve(id),
            Row::Session { id, .. } => self.resume(id),
            Row::Bookmark { url, .. } | Row::Recall { url, .. } => {
                if let Some(active) = self.active_view() {
                    if let Some(tab) = self.tab_mut(active) {
                        tab.next_kind = Some(Kind::Chosen);
                    }
                    self.user_navigates(active);
                    self.engine.navigate(active, &url);
                    self.engine.focus(active);
                }
            }
            Row::Search(text) => {
                let url = self.engines.template(&self.search_engine).url(&text);
                if let Some(active) = self.active_view() {
                    if let Some(tab) = self.tab_mut(active) {
                        tab.next_kind = Some(Kind::Chosen);
                    }
                    self.user_navigates(active);
                    self.engine.navigate(active, &url);
                    self.engine.focus(active);
                }
            }
        }
    }

    /// The shelf items whose address and title have every word of `text`, newest first, `limit`
    /// at most: the list's row 3 (shelved tabs). Not for `>` (commands) or nothing typed.
    fn shelved_matching(&self, text: &str, limit: usize) -> Vec<Row> {
        let text = text.trim().to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() || text.starts_with('>') {
            return Vec::new();
        }
        let fits = |s: &&Shelved| {
            let address = s.item.url.split_once("://").map_or("", |(_, rest)| rest);
            let found = format!("{address}\n{}", s.item.title).to_lowercase();
            words.iter().all(|w| found.contains(w))
        };
        let found = self.shelf.iter().rev().filter(fits).take(limit);
        let row = |s: &Shelved| Row::Shelved {
            id: s.item.id,
            url: s.item.url.clone(),
            title: s.item.title.clone(),
        };
        found.map(row).collect()
    }

    /// The saved sessions whose name, or a tab's address or title, has every word of `text`,
    /// newest first, `limit` at most. Not for `>` (commands) or nothing typed.
    fn bookmarks_matching(&self, text: &str, limit: usize) -> Vec<Row> {
        let text = text.trim().to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() || text.starts_with('>') {
            return Vec::new();
        }
        let fits = |b: &&Bookmark| {
            let address = b.url.split_once("://").map_or("", |(_, rest)| rest);
            let found = format!("{address}\n{}\n{}", b.title, b.folder).to_lowercase();
            words.iter().all(|w| found.contains(w))
        };
        let found = self.bookmarks.iter().rev().filter(fits).take(limit);
        let row = |b: &Bookmark| Row::Bookmark {
            url: b.url.clone(),
            title: b.title.clone(),
        };
        found.map(row).collect()
    }

    /// The persona an import puts its tabs, history and sign-ins in: `id` if it is one (never a
    /// burner), else the first.
    fn import_persona(&self, id: &str) -> String {
        let kept = self.personas.iter().filter(|p| !p.burner);
        let mut kept = kept.map(|p| p.id.clone()).peekable();
        let first = kept.peek().cloned();
        (kept.find(|p| p == id).or(first))
            .or_else(|| self.tabs.first().map(|t| t.persona.clone()))
            .unwrap_or_default()
    }

    /// What `on` asks for from `source` (D156), each kind on its own: the last session's open tabs
    /// (a saved session per window), bookmarks (those not kept yet), history (within the days the
    /// history keeps; not with the history off), sign-ins (cookies) and passwords (into the
    /// vault). Tabs, history and sign-ins go into `persona`. The reply counts what came, and
    /// `notes` say what did not and why. Nothing of a secret is logged.
    fn import_from(
        &mut self,
        source: &import::Source,
        on: impl Fn(&str) -> bool,
        persona: &str,
    ) -> Value {
        let mut reply = json!({ "name": source.name });
        let mut notes: Vec<String> = Vec::new();
        // The hosts of the tabs and pages brought: their icons come too (D159).
        let mut hosts = HashSet::new();
        if on("tabs") {
            match import::tabs(source) {
                Ok(windows) => {
                    let urls = windows.iter().flatten().map(|t| t.url.as_str());
                    hosts.extend(urls.filter_map(renegade_shield::host));
                    reply["tabs"] = json!(windows.iter().map(Vec::len).sum::<usize>());
                    for (i, window) in windows.iter().enumerate() {
                        let name = match windows.len() {
                            1 => format!("Tabs from {}", source.name),
                            _ => format!("Tabs from {}, window {}", source.name, i + 1),
                        };
                        self.save_imported_tabs(name, window, persona);
                    }
                }
                Err(e) => notes.push(format!("Open tabs: {e}.")),
            }
        }
        if on("bookmarks") {
            match import::bookmarks(source) {
                Ok(entries) => {
                    let next = self.bookmarks.iter().map(|b| b.id).max().unwrap_or(0) + 1;
                    let added = import::new_bookmarks(&self.bookmarks, entries, next, now());
                    reply["bookmarks"] = json!(added.len());
                    if !added.is_empty() {
                        self.store.save_bookmarks(added.clone());
                        self.bookmarks.extend(added);
                    }
                }
                Err(e) => notes.push(format!("Bookmarks: {e}.")),
            }
        }
        if on("history") && !self.history_off {
            let now = now();
            let since = self.history_days.map_or(0, |d| now - i64::from(d) * DAY_MS);
            match import::history(source, since) {
                Ok(pages) => {
                    for page in &pages {
                        (self.history).imported(&page.url, &page.title, persona, page.at, now);
                    }
                    hosts.extend(pages.iter().filter_map(|p| renegade_shield::host(&p.url)));
                    reply["history"] = json!(pages.len());
                    self.save_history();
                }
                Err(e) => notes.push(format!("History: {e}.")),
            }
        }
        if on("cookies") {
            match import::secrets::cookies(source, now()) {
                Ok(found) => {
                    reply["cookies"] = json!(found.items.len());
                    if found.protected > 0 {
                        notes.push(format!(
                            "{} protects its sign-ins ({} cookies), so they stay there: sign in \
                             again in Renegade.",
                            source.browser, found.protected
                        ));
                    }
                    if !found.items.is_empty() {
                        self.engine.set_cookies(persona, found.items);
                    }
                }
                Err(e) => notes.push(format!("Sign-ins: {e}.")),
            }
        }
        if on("passwords") {
            match import::secrets::logins(source) {
                Ok(found) => {
                    match self.logins.import_read(&found.items) {
                        Ok((added, _)) => reply["passwords"] = json!(added),
                        Err(e) => notes.push(format!("Passwords: {e}.")),
                    }
                    if found.protected > 0 {
                        notes.push(format!(
                            "{} protects {} of its passwords: {}, then import that file in \
                             Settings › Vault.",
                            source.browser,
                            found.protected,
                            import::export_steps(&source.browser)
                        ));
                    }
                }
                Err(e) => notes.push(format!(
                    "Passwords: {e}. {}, then import that file in Settings › Vault.",
                    import::export_steps(&source.browser)
                )),
            }
        }
        if !self.history_off {
            for (host, png) in import::favicons(source, &hosts) {
                // An icon Renegade already has is its own, newer one.
                if self.favicons.png(&host).is_none() && self.favicons.set(&host, png.clone()) {
                    let site = renegade_shield::site(&format!("https://{host}/"));
                    self.store
                        .save_favicon(&host, &site.unwrap_or_else(|| host.clone()), png);
                }
            }
        }
        reply["notes"] = json!(notes);
        // Counts only: a profile's name may be a person's, and nothing of a secret is logged.
        let counted = ["tabs", "bookmarks", "history", "cookies", "passwords"]
            .map(|kind| format!("{kind} {}", reply[kind]));
        log::info!(
            "import from {}: {}, {} notes",
            source.browser,
            counted.join(", "),
            notes.len()
        );
        reply
    }

    /// A window of another browser's tabs as saved session `name`, in `persona`, unless the same
    /// is kept already.
    fn save_imported_tabs(&mut self, name: String, window: &[import::Tab], persona: &str) {
        let tabs = (window.iter())
            .map(|t| SavedTab {
                url: t.url.clone(),
                title: t.title.clone(),
                persona: persona.to_owned(),
                pinned: t.pinned,
                ..SavedTab::default()
            })
            .collect();
        let session = NamedSession {
            id: self.sessions.iter().map(|s| s.id).max().unwrap_or(0) + 1,
            name,
            created: now(),
            tabs,
            summary: String::new(),
        };
        // Imported again (D161): a window kept already, the same tabs, is not kept twice.
        if self.sessions.iter().any(|s| same_session(s, &session)) {
            return;
        }
        self.store.save_named_session(session.clone());
        self.sessions.push(session);
    }

    /// Ctrl+D or the star: the showing web page bookmarked, or its bookmark deleted. Never in a
    /// burner (nothing of a burner reaches the disk).
    fn toggle_bookmark(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !tab.url.starts_with("http") || self.in_burner(tab.view) {
            return;
        }
        if let Some(at) = self.bookmarks.iter().position(|b| b.url == tab.url) {
            let gone = self.bookmarks.remove(at);
            self.store.delete_bookmark(gone.id);
            return;
        }
        let bookmark = Bookmark {
            id: self.bookmarks.iter().map(|b| b.id).max().unwrap_or(0) + 1,
            url: tab.url.clone(),
            title: tab.title.clone(),
            folder: String::new(),
            added: now(),
        };
        self.store.save_bookmarks(vec![bookmark.clone()]);
        self.bookmarks.push(bookmark);
    }

    fn sessions_matching(&self, text: &str, limit: usize) -> Vec<Row> {
        let text = text.trim().to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() || text.starts_with('>') {
            return Vec::new();
        }
        let fits = |s: &&NamedSession| {
            let tabs = s.tabs.iter().map(|t| {
                format!(
                    "{}
{}",
                    t.url, t.title
                )
            });
            let found = std::iter::once(s.name.clone())
                .chain(tabs)
                .collect::<Vec<_>>();
            let found = found
                .join(
                    "
",
                )
                .to_lowercase();
            words.iter().all(|w| found.contains(w))
        };
        let found = self.sessions.iter().rev().filter(fits).take(limit);
        let row = |s: &NamedSession| Row::Session {
            id: s.id,
            name: s.name.clone(),
            count: s.tabs.len(),
        };
        found.map(row).collect()
    }

    /// The destination of row `index` of the list, if it is a destination's row.
    fn listed_destination(&self, index: &Value) -> Option<usize> {
        let index = usize::try_from(index.as_u64()?).ok()?;
        match self.omnibox.items.get(index)? {
            Row::Item(Item { destination, .. }) => Some(*destination),
            _ => None,
        }
    }

    /// The list again for what is typed, as the address bar asked for it last.
    fn relist(&mut self) -> Value {
        let (typed, anchor) = (self.omnibox.typed.clone(), self.omnibox.anchor.clone());
        self.suggest(&typed, &anchor)
    }

    fn save_never_suggested(&self) {
        let sites = self.history.never_suggested().join("\n");
        self.store.set(NEVER_SUGGEST, &sites);
    }

    /// A command row picked: what the shell's own buttons and menus do.
    fn run_command(&mut self, command: omnibox::Command) {
        let (rpc, body) = match command {
            omnibox::Command::NewTab => ("newTab", json!({})),
            omnibox::Command::Burner => ("newPersona", json!({ "burner": true, "newTab": true })),
            omnibox::Command::CloseTab => {
                ("close", json!({ "id": self.active_view().map(|v| v.0) }))
            }
            omnibox::Command::PauseShield => {
                ("pauseShield", json!({ "paused": true, "scope": "site" }))
            }
            omnibox::Command::Settings => ("openSettings", json!({})),
            omnibox::Command::Triage => {
                self.triage_asked = true;
                return;
            }
            omnibox::Command::SaveWindow => ("saveWindow", json!({})),
            omnibox::Command::Split | omnibox::Command::Unsplit => {
                return self.set_split(command == omnibox::Command::Split);
            }
        };
        self.rpc(rpc, &body);
    }

    /// A login field of the showing tab's top frame took the keyboard, at `field` (x, y, width,
    /// height, in the page's CSS pixels): the vault's logins for the site, in the list under it,
    /// and a strong password first if its form asks for a `new` one; or, for a `contact` field,
    /// the saved details.
    fn vault_focus(&mut self, view: ViewId, field: [f64; 4], new: bool, contact: bool) {
        let Some(tab) = self.tabs.get(self.active).filter(|t| t.view == view) else {
            return;
        };
        let (page, zoom) = (tab.url.clone(), f64::from(tab.zoom) / 100.0);
        let persona = (!self.in_burner(view)).then(|| tab.persona.clone());
        let personas = &self.personas;
        let label = |id: &str| {
            let persona = personas.iter().find(|p| p.id == id);
            persona.map_or_else(|| id.to_owned(), |p| p.label.clone())
        };
        let event = match contact {
            true => self.logins.focus_contact(view),
            false => (self.logins).focus(view, &page, persona.as_deref(), new, label),
        };
        let Some(event) = event else {
            self.hide_list();
            return;
        };
        let rows = i32::try_from(self.logins.listing().unwrap_or(0)).unwrap_or(0);
        let [x, y, width, height] = field.map(|v| (v * zoom).round() as i32);
        let content = self.content;
        let width = width.clamp(260, content.width.max(260));
        let rect = Rect {
            x: (content.x + x).clamp(
                content.x,
                (content.x + content.width - width).max(content.x),
            ),
            y: (content.y + y + height).clamp(content.y, content.y + content.height.max(0)),
            width,
            height: rows * omnibox::ROW_HEIGHT + 2 * omnibox::PADDING,
        };
        self.show_popup(rect);
        self.dispatch_list(&event);
    }

    /// Settings at `#<hash>`, in its open tab if it has one, shown.
    /// Ctrl+J and the toolbar's button: the downloads page, in its tab if one shows it (D172).
    fn open_downloads(&mut self) {
        match (self.tabs.iter()).position(|t| pages::is_page(&t.url, "downloads")) {
            Some(index) => self.select(index),
            None => {
                self.add_tab(pages::DOWNLOADS_URL.into());
                self.select(self.tabs.len() - 1);
            }
        }
    }

    /// The engine reported a download: listed, and kept unless it is a burner's (D172).
    fn download_changed(&mut self, download: Download) {
        let url = download.url.clone();
        let tab = (self.tab_ref(download.view)).map(|t| (t.url.clone(), t.persona.clone()));
        let burner = self.in_burner(download.view);
        let persona = tab
            .as_ref()
            .map_or_else(|| self.current_persona(), |t| t.1.clone());
        let origin = move || crate::downloads::Origin {
            // The site of the page it came from, else of the file's own address.
            site: (tab.as_ref().and_then(|t| renegade_shield::site(&t.0)))
                .or_else(|| renegade_shield::site(&url))
                .unwrap_or_default(),
            persona,
            burner,
        };
        if let Some(write) = self.downloads.update(download, origin, now()) {
            self.store.save_download(write);
        }
    }

    /// The commands of the downloads page (D172).
    fn downloads_rpc(&mut self, command: &str, body: &Value) -> Value {
        match command {
            // `check`: the page just opened, so missing files are looked for ("Deleted").
            "list" => {
                if body["check"] == true {
                    self.downloads.check_files();
                }
                return json!({ "downloads": self.downloads.json() });
            }
            // Clear history: `days` old and older, or (none) everything; not what runs.
            "clear" => {
                let before = match body["days"].as_i64() {
                    Some(days) if days > 0 => now() - days * DAY_MS,
                    Some(_) => return json!({ "error": "not a number of days" }),
                    None => i64::MAX,
                };
                let write = self.downloads.clear(before);
                self.store.save_download(write);
                return json!({ "ok": true });
            }
            "act" => {}
            _ => return json!({ "error": "unknown command" }),
        }
        let Some(entry) = body["id"].as_i64().and_then(|id| self.downloads.get(id)) else {
            return json!({ "error": "unknown download" });
        };
        let (id, engine, running, done) =
            (entry.row.id, entry.engine, entry.running(), entry.done());
        let (paused, path) = (entry.paused, PathBuf::from(&entry.row.path));
        let crx = entry.row.name.to_ascii_lowercase().ends_with(".crx");
        let (url, persona, view) = (entry.row.url.clone(), entry.row.persona.clone(), entry.view);
        let engine_action = match body["action"].as_str().unwrap_or_default() {
            // A finished `.crx`: Renegade's own install question (D93), never Windows' or
            // Chrome's handler.
            "open" if done && crx => {
                self.open_settings_at(&format!("crx={id}"));
                return json!({ "ok": true });
            }
            "open" if done => {
                self.engine.open_download(&path, false);
                return json!({ "ok": true });
            }
            "show" if !path.as_os_str().is_empty() => {
                self.engine.open_download(&path, true);
                return json!({ "ok": true });
            }
            "retry" if !running && !done => {
                // From its own tab if it is still open, else one of its persona, else the
                // showing one.
                let tab = (view.filter(|&v| self.tab_ref(v).is_some()))
                    .or_else(|| {
                        self.all_tabs()
                            .find(|t| t.persona == persona)
                            .map(|t| t.view)
                    })
                    .or_else(|| self.active_view());
                let Some(tab) = tab else {
                    return json!({ "error": "no tab to download from" });
                };
                self.engine.start_download(tab, &url);
                // The new download takes its place.
                if let Some(write) = self.downloads.remove(id) {
                    self.store.save_download(write);
                }
                return json!({ "ok": true });
            }
            "remove" if !running => {
                if let Some(write) = self.downloads.remove(id) {
                    self.store.save_download(write);
                }
                return json!({ "ok": true });
            }
            "cancel" if running => DownloadAction::Cancel,
            "pause" if running && !paused => DownloadAction::Pause,
            "resume" if running && paused => DownloadAction::Resume,
            _ => return json!({ "error": "not now" }),
        };
        match engine {
            Some(engine) => self.engine.download_action(engine, engine_action),
            None => return json!({ "error": "not now" }),
        }
        json!({ "ok": true })
    }

    fn open_settings_at(&mut self, hash: &str) {
        let url = format!("{}#{hash}", pages::SETTINGS_URL);
        match (self.tabs.iter()).position(|t| pages::is_page(&t.url, "settings")) {
            Some(index) => {
                self.engine.navigate(self.tabs[index].view, &url);
                self.select(index);
            }
            None => {
                self.add_tab(url);
                self.select(self.tabs.len() - 1);
            }
        }
    }

    /// Row `index` of the vault's list was picked: its login fills the showing tab's page, or
    /// (`open`) the tab moves to the login's persona.
    fn vault_pick(&mut self, index: usize, open: bool) {
        let page = self.tabs.get(self.active).map(|t| t.url.clone());
        let picked = page.and_then(|page| self.logins.pick(index, open, &page));
        self.hide_list();
        match picked {
            Some((view, Picked::Fill(script))) if self.active_view() == Some(view) => {
                self.engine.run_script(view, &script);
                self.name_from_vault();
            }
            Some((view, Picked::OpenIn(persona))) => {
                if let Some(index) = self.tabs.iter().position(|t| t.view == view) {
                    self.move_tab(index, persona);
                }
            }
            Some((_, Picked::OpenSettings)) => {
                self.rpc("openSettings", &json!({}));
            }
            _ => {}
        }
    }

    /// An event for the list's page, once it has loaded (before, it asks for its rows itself).
    fn dispatch_list(&self, event: &Value) {
        if let Some(popup) = self.omnibox.popup {
            let script = format!("window.renegade && renegade.dispatch({event})");
            self.engine.run_script(popup, &script);
        }
    }
}

/// Whether saved sessions `a` and `b` are the same: name, and each tab's address and persona,
/// in order.
fn same_session(a: &NamedSession, b: &NamedSession) -> bool {
    a.name == b.name
        && a.tabs.len() == b.tabs.len()
        && (a.tabs.iter().zip(&b.tabs)).all(|(x, y)| x.url == y.url && x.persona == y.persona)
}

/// The imported sessions (`Tabs from …`, D156) that repeat an earlier one exactly: what running an
/// import twice left before D161. Only exact copies, so nothing the user could miss goes.
fn repeated_imports(sessions: &[NamedSession]) -> Vec<i64> {
    (sessions.iter().enumerate())
        .filter(|(i, s)| {
            s.name.starts_with("Tabs from ")
                && sessions[..*i]
                    .iter()
                    .any(|earlier| same_session(earlier, s))
        })
        .map(|(_, s)| s.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_workers_script_goes_through_the_body_filter_with_cookies_only_on_its_own_site() {
        let worker = |url: &str| Request {
            kind: ResourceKind::SharedWorker,
            url: url.into(),
            page: "https://www.a.example/".into(),
            identity: "{}".into(),
            ..Default::default()
        };
        let own = through_body_filter(Verdict::Allow, &worker("https://a.example/w.js"));
        let Verdict::Rewrite(own) = own else {
            panic!("{own:?}")
        };
        assert!(own.filter_body && own.cookies);
        let other = through_body_filter(Verdict::Allow, &worker("https://b.example/w.js"));
        assert!(matches!(other, Verdict::Rewrite(r) if r.filter_body && !r.cookies));
        let rewrite = renegade_engine::Rewrite {
            gpc: true,
            ..Default::default()
        };
        let kept = through_body_filter(Verdict::Rewrite(rewrite), &worker("https://b.example/"));
        assert!(matches!(kept, Verdict::Rewrite(r) if r.filter_body && r.gpc));
        assert_eq!(
            through_body_filter(Verdict::Block, &worker("https://b.example/")),
            Verdict::Block
        );
    }
    use renegade_engine::{Call, FakeEngine, gesture::Gesture};

    pub(super) const SHELL: ViewId = ViewId(1);
    const A: ViewId = ViewId(2);
    const B: ViewId = ViewId(3);

    /// The calls since last asked, without the events pushed to the shell.
    fn commands(fake: &FakeEngine) -> Vec<Call> {
        fake.take_calls()
            .into_iter()
            .filter(|call| {
                !matches!(
                    call,
                    Call::RunScript(..)
                        | Call::SetSecureDns(_)
                        | Call::KeepRunning(_)
                        | Call::SetGestures(_)
                )
            })
            .collect()
    }

    /// The events pushed to the shell since last asked.
    fn pushed(fake: &FakeEngine) -> Vec<Value> {
        fake.take_calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::RunScript(SHELL, js) => js
                    .strip_prefix("renegade.dispatch(")
                    .and_then(|js| js.strip_suffix(')'))
                    .and_then(|json| serde_json::from_str(json).ok()),
                _ => None,
            })
            .collect()
    }

    fn ctrl(code: u16) -> Key {
        Key {
            code,
            ctrl: true,
            ..Key::default()
        }
    }

    fn engines() -> SearchEngines {
        SearchEngines::from_pack(include_str!("../../../packs/search/engines.json")).unwrap()
    }

    /// A store that keeps nothing beyond the test.
    fn memory() -> Writer {
        renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer()
    }

    /// Shield with no lists: nothing to download, nothing on disk.
    fn no_lists() -> ShieldLists {
        let dir = std::env::temp_dir().join("renegade-app-test-no-lists");
        ShieldLists::open(dir, Vec::new(), None, Vec::new(), "")
    }

    fn with_urls(urls: &[&str]) -> Start {
        Start {
            urls: urls.iter().map(|u| u.to_string()).collect(),
            ..Start::default()
        }
    }

    /// A database file of its own in the temp directory, removed when dropped.
    struct TempDb(std::path::PathBuf);

    impl TempDb {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("renegade-app-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> std::path::PathBuf {
            self.0.join("renegade.db")
        }

        fn store(&self) -> renegade_store::Store {
            renegade_store::Store::open(&self.path()).unwrap()
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A browser started with tabs A and B, A showing, its calls so far taken.
    pub(super) fn started() -> (FakeEngine, Browser<FakeEngine>) {
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            memory(),
            with_urls(&["a", "b"]),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        (fake, browser)
    }

    pub(super) fn rpc(browser: &Browser<FakeEngine>, command: &str, body: Value) -> PageResponse {
        browser.on_page_request(PageRequest {
            url: format!("renegade://shell/rpc/{command}"),
            method: "POST".into(),
            body: body.to_string().into_bytes(),
            from_shell: true,
            ..PageRequest::default()
        })
    }

    #[test]
    fn a_tab_is_muted_and_unmuted() {
        let (fake, browser) = started();
        rpc(&browser, "mute", json!({ "id": B.0, "muted": true }));
        assert!(
            fake.take_calls()
                .contains(&Call::PageCommand(B, PageCommand::Mute))
        );
        let state = rpc_json(&browser, "ready", json!({}));
        let tabs = state["tabs"].as_array().unwrap();
        let muted: Vec<bool> = tabs.iter().map(|t| t["muted"] == true).collect();
        assert_eq!(muted, [false, true]);
        rpc(&browser, "mute", json!({ "id": B.0, "muted": false }));
        assert!(
            fake.take_calls()
                .contains(&Call::PageCommand(B, PageCommand::Unmute))
        );
    }

    #[test]
    fn a_muted_tab_stays_muted_on_another_page() {
        let (fake, browser) = started();
        rpc(&browser, "mute", json!({ "id": B.0, "muted": true }));
        fake.take_calls();
        let url = "https://other.example/".to_owned();
        fake.script([EngineEvent::AddressChanged { view: B, url }]);
        fake.replay(&browser);
        assert!(
            fake.take_calls()
                .contains(&Call::PageCommand(B, PageCommand::Mute))
        );
        // An unmuted tab is left alone.
        let url = "https://other.example/".to_owned();
        fake.script([EngineEvent::AddressChanged { view: A, url }]);
        fake.replay(&browser);
        assert!(
            !fake
                .take_calls()
                .contains(&Call::PageCommand(A, PageCommand::Mute))
        );
    }

    fn tab(url: &str) -> ViewOptions {
        ViewOptions {
            url: url.into(),
            persona: renegade_personas::FIRST.into(),
            window: SHELL,
            // The page agent's start: no lists, no rules, no heuristics.
            agent_data: r#"{"consent":null,"gates":null,"heuristics":null,"hide":[],"walls":null}"#
                .into(),
            ..Default::default()
        }
    }

    #[test]
    fn keys_map_to_chromes_shortcuts() {
        use Command::*;
        let shift = |mut k: Key| {
            k.shift = true;
            k
        };
        let plain = |code: u16| Key {
            code,
            ..Key::default()
        };
        let alt_d = Key {
            code: VK_D,
            alt: true,
            ..Key::default()
        };
        assert_eq!(shortcut(ctrl(VK_TAB)), Some(NextTab));
        assert_eq!(shortcut(ctrl(VK_NEXT)), Some(NextTab));
        assert_eq!(shortcut(shift(ctrl(VK_TAB))), Some(PreviousTab));
        assert_eq!(shortcut(ctrl(VK_PRIOR)), Some(PreviousTab));
        assert_eq!(shortcut(ctrl(VK_1)), Some(SelectTab(0)));
        assert_eq!(shortcut(ctrl(VK_8)), Some(SelectTab(7)));
        assert_eq!(shortcut(ctrl(VK_9)), Some(LastTab));
        assert_eq!(shortcut(ctrl(VK_T)), Some(NewTab));
        assert_eq!(shortcut(ctrl(VK_W)), Some(CloseTab));
        assert_eq!(shortcut(ctrl(VK_F4)), Some(CloseTab));
        assert_eq!(shortcut(ctrl(VK_L)), Some(FocusAddress));
        assert_eq!(shortcut(alt_d), Some(FocusAddress));
        assert_eq!(shortcut(plain(VK_F6)), Some(SwitchFocus));
        assert_eq!(shortcut(shift(plain(VK_F6))), Some(SwitchFocus));
        assert_eq!(shortcut(ctrl(VK_F)), Some(Page(PageCommand::Find)));
        assert_eq!(shortcut(ctrl(VK_P)), Some(Page(PageCommand::Print)));
        assert_eq!(shortcut(ctrl(VK_OEM_PLUS)), Some(Page(PageCommand::ZoomIn)));
        assert_eq!(
            shortcut(shift(ctrl(VK_OEM_PLUS))),
            Some(Page(PageCommand::ZoomIn))
        );
        assert_eq!(shortcut(ctrl(VK_ADD)), Some(Page(PageCommand::ZoomIn)));
        assert_eq!(
            shortcut(ctrl(VK_OEM_MINUS)),
            Some(Page(PageCommand::ZoomOut))
        );
        assert_eq!(
            shortcut(ctrl(VK_SUBTRACT)),
            Some(Page(PageCommand::ZoomOut))
        );
        assert_eq!(shortcut(ctrl(VK_0)), Some(Page(PageCommand::ZoomReset)));
        assert_eq!(
            shortcut(ctrl(VK_NUMPAD0)),
            Some(Page(PageCommand::ZoomReset))
        );
        assert_eq!(shortcut(plain(VK_F11)), Some(ToggleFullscreen));
        assert_eq!(shortcut(shift(ctrl(VK_N))), Some(NewBurnerTab));
        assert_eq!(shortcut(shift(ctrl(VK_DELETE))), Some(Scrub));
        assert_eq!(shortcut(shift(ctrl(VK_A))), Some(PersonaSwitcher));
        assert_eq!(shortcut(shift(ctrl(VK_B))), Some(ToggleSidebar));
        assert_eq!(shortcut(shift(ctrl(VK_T))), Some(ReopenClosed));
        // Ctrl+N opens a window of ours, never one of Chrome's (D140).
        assert_eq!(shortcut(ctrl(VK_N)), Some(NewWindow));
        // Esc is the page's, except to leave F11's full screen (see `on_key`).
        assert_eq!(shortcut(plain(VK_ESCAPE)), None);
        assert_eq!(shortcut(plain(VK_F)), None);
        // Typing, and Ctrl+Shift+W (Chrome's close window), are the page's.
        assert_eq!(shortcut(Key::default()), None);
        assert_eq!(shortcut(shift(ctrl(VK_W))), None);
        assert_eq!(shortcut(plain(VK_W)), None);
    }

    #[test]
    fn start_opens_the_window_and_shows_the_first_tab() {
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            memory(),
            with_urls(&["a", "b"]),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let mut calls = fake.take_calls();
        // The mouse gestures are told first too (D174).
        let told = calls
            .iter()
            .position(|c| matches!(c, Call::SetGestures(s) if s.on));
        calls.remove(told.expect("gestures told at start"));
        assert_eq!(
            calls,
            [
                Call::SetSecureDns(false),
                Call::KeepRunning(Vec::new()),
                Call::OpenWindow {
                    shell_url: "renegade://shell/".into(),
                    bounds: None,
                    view: SHELL
                },
                Call::CreateView {
                    view: A,
                    opts: tab("a")
                },
                Call::CreateView {
                    view: B,
                    opts: tab("b")
                },
                Call::SetVisible(A, true),
                Call::Focus(A),
            ]
        );
    }

    #[test]
    fn starting_on_a_new_tab_gives_the_shell_the_keyboard() {
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            memory(),
            Start::default(),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        assert_eq!(fake.take_calls().last(), Some(&Call::Focus(SHELL)));
    }

    #[test]
    fn tabs_go_where_the_shell_says() {
        let (fake, browser) = started();
        let rect = Rect {
            x: 200,
            y: 48,
            width: 800,
            height: 600,
        };
        let layout = json!({"x": 200, "y": 48, "width": 800, "height": 600});
        assert_eq!(rpc(&browser, "layout", layout).status, 200);
        assert_eq!(
            commands(&fake),
            [Call::SetBounds(A, rect), Call::SetBounds(B, rect)]
        );
        // Nonsense sizes become zero, not a panic.
        rpc(
            &browser,
            "layout",
            json!({"x": -5, "width": "wide", "height": 1e12}),
        );
        assert_eq!(commands(&fake)[0], Call::SetBounds(A, Rect::default()));
    }

    #[test]
    fn the_shell_says_when_the_window_cannot_be_seen() {
        let (fake, browser) = started();
        assert_eq!(rpc(&browser, "shown", json!({"shown": false})).status, 200);
        assert_eq!(commands(&fake), [Call::WindowShown(SHELL, false)]);
        rpc(&browser, "shown", json!({"shown": true}));
        assert_eq!(commands(&fake), [Call::WindowShown(SHELL, true)]);
        // Anything else counts as shown: a page must never stay hidden by mistake.
        rpc(&browser, "shown", json!({}));
        assert_eq!(commands(&fake), [Call::WindowShown(SHELL, true)]);
    }

    #[test]
    fn switching_tabs_hides_the_old_one_and_focuses_the_new_one() {
        let (fake, browser) = started();
        assert!(browser.on_key(SHELL, ctrl(VK_TAB)));
        assert_eq!(
            commands(&fake),
            [
                Call::SetVisible(B, true),
                Call::Focus(B),
                Call::SetVisible(A, false)
            ]
        );
        // Wraps around, and a tab number past the end does nothing.
        assert!(browser.on_key(B, ctrl(VK_TAB)));
        assert_eq!(commands(&fake)[0], Call::SetVisible(A, true));
        assert!(browser.on_key(A, ctrl(b'5'.into())));
        assert!(commands(&fake).is_empty());
        // A click in the tab list selects by id.
        rpc(&browser, "select", json!({ "id": B.0 }));
        assert_eq!(
            commands(&fake)[..2],
            [Call::SetVisible(B, true), Call::Focus(B)]
        );
        rpc(&browser, "select", json!({ "id": 99 }));
        assert!(commands(&fake).is_empty());
    }

    #[test]
    fn focus_moves_between_the_address_bar_and_the_tab() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        let f6 = Key {
            code: VK_F6,
            ..Key::default()
        };
        assert!(browser.on_key(A, f6));
        assert_eq!(commands(&fake), [Call::Focus(SHELL)]);
        assert!(browser.on_key(SHELL, f6));
        assert_eq!(commands(&fake), [Call::Focus(A)]);
        assert!(browser.on_key(A, ctrl(VK_L)));
        assert_eq!(pushed(&fake)[0], json!({ "type": "focusAddress" }));
        // Focus goes to the page: the shell drops its own.
        fake.script([EngineEvent::FocusChanged(Some(A))]);
        fake.replay(&browser);
        assert_eq!(pushed(&fake)[0], json!({ "type": "blur" }));
        fake.script([
            EngineEvent::FocusLeaving {
                view: A,
                forward: true,
            },
            EngineEvent::FocusLeaving {
                view: SHELL,
                forward: false,
            },
        ]);
        fake.replay(&browser);
        assert_eq!(commands(&fake), [Call::Focus(SHELL), Call::Focus(A)]);
        rpc(&browser, "focusPage", json!({}));
        assert_eq!(commands(&fake), [Call::Focus(A)]);
    }

    #[test]
    fn ctrl_t_opens_a_new_tab_page_with_the_address_bar_focused() {
        let (fake, browser) = started();
        assert!(browser.on_key(A, ctrl(VK_T)));
        let c = ViewId(4);
        assert_eq!(
            commands(&fake),
            [
                Call::CreateView {
                    view: c,
                    opts: tab("renegade://newtab/")
                },
                Call::SetVisible(c, true),
                Call::Focus(c),
                Call::SetVisible(A, false),
                Call::Focus(SHELL),
            ]
        );
        rpc(&browser, "newTab", json!({}));
        assert_eq!(commands(&fake).len(), 5);
    }

    #[test]
    fn the_address_bar_opens_addresses_and_searches_the_rest() {
        let (fake, browser) = started();
        rpc(&browser, "go", json!({ "text": "example.org" }));
        assert_eq!(
            commands(&fake),
            [
                Call::Navigate(A, "https://example.org".into()),
                Call::Focus(A)
            ]
        );
        rpc(&browser, "go", json!({ "text": "two words" }));
        let calls = commands(&fake);
        assert!(matches!(&calls[0], Call::Navigate(A, url) if url.ends_with("two%20words")));
        rpc(&browser, "go", json!({ "text": "  " }));
        rpc(&browser, "go", json!({ "nothing": 1 }));
        assert!(commands(&fake).is_empty());
        rpc(&browser, "back", json!({}));
        rpc(&browser, "reload", json!({}));
        assert_eq!(
            commands(&fake),
            [
                Call::Nav(A, Nav::Back),
                Call::Focus(A),
                Call::Nav(A, Nav::Reload),
                Call::Focus(A)
            ]
        );
    }

    #[test]
    fn closing_the_showing_tab_shows_its_neighbour() {
        let (fake, browser) = started();
        // Opened from B, the last tab: it goes after B (links open after their opener).
        fake.script([EngineEvent::OpenRequested {
            opener: B,
            url: "c".into(),
            background: true,
        }]);
        fake.replay(&browser);
        let c = ViewId(4);
        assert!(browser.on_key(A, ctrl(VK_W)));
        fake.script([EngineEvent::ViewClosed {
            view: A,
            with_window: false,
        }]);
        fake.replay(&browser);
        let calls = commands(&fake);
        assert_eq!(
            calls[1..],
            [
                Call::CloseView(A),
                Call::SetVisible(B, true),
                Call::Focus(B)
            ]
        );
        // The last tab closes: the one to its left shows. The close button closes by id.
        assert!(browser.on_key(B, ctrl(VK_9)));
        fake.script([EngineEvent::ViewClosed {
            view: c,
            with_window: false,
        }]);
        fake.replay(&browser);
        assert_eq!(
            commands(&fake)[3..],
            [Call::SetVisible(B, true), Call::Focus(B)]
        );
        rpc(&browser, "close", json!({ "id": B.0 }));
        assert_eq!(commands(&fake), [Call::CloseView(B)]);
    }

    #[test]
    fn opened_links_become_tabs() {
        let (fake, browser) = started();
        fake.script([
            EngineEvent::OpenRequested {
                opener: A,
                url: "c".into(),
                background: false,
            },
            EngineEvent::OpenRequested {
                opener: A,
                url: "d".into(),
                background: true,
            },
        ]);
        fake.replay(&browser);
        let (c, d) = (ViewId(4), ViewId(5));
        assert_eq!(
            commands(&fake),
            [
                Call::CreateView {
                    view: c,
                    opts: tab("c")
                },
                Call::SetVisible(c, true),
                Call::Focus(c),
                Call::SetVisible(A, false),
                Call::CreateView {
                    view: d,
                    opts: tab("d")
                },
            ]
        );
    }

    #[test]
    fn tabs_keep_their_personas_and_new_tabs_take_the_one_last_active_or_their_openers() {
        let identity = renegade_personas::IdentityPack::from_json(include_str!(
            "../../../packs/identity/characters.json"
        ))
        .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let work =
            Persona::new(&identity, Some("Work"), false, std::slice::from_ref(&first)).unwrap();
        let (me, work) = (first.id.clone(), work.clone());
        let saved = |url: &str, persona: &str| SavedTab {
            url: url.into(),
            title: String::new(),
            persona: persona.into(),
            ..SavedTab::default()
        };
        let db = TempDb::new("personas");
        let fake = FakeEngine::new();
        let start = Start {
            session: vec![Session {
                window: None,
                // A persona deleted since: its tab comes back as the first.
                tabs: vec![saved("a", &me), saved("b", &work.id), saved("x", "gone")],
                active: 1,
                ..Session::default()
            }],
            urls: vec!["c".into()],
            personas: vec![first, work.clone()],
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let created = |fake: &FakeEngine| -> Vec<(String, String)> {
            fake.take_calls()
                .into_iter()
                .filter_map(|call| match call {
                    Call::CreateView { opts, .. } => Some((opts.url, opts.persona)),
                    _ => None,
                })
                .collect()
        };
        let pair = |url: &str, persona: &str| (url.to_owned(), persona.to_owned());
        // The command line's address opens as the persona last active: b's.
        assert_eq!(
            created(&fake),
            [
                pair("a", &me),
                pair("b", &work.id),
                pair("x", &me),
                pair("c", &work.id)
            ]
        );
        let (a, b) = (ViewId(2), ViewId(3));
        // A new tab continues as the showing tab's persona: c's, then a's.
        assert!(browser.on_key(a, ctrl(VK_T)));
        assert!(browser.on_key(a, ctrl(VK_1)));
        assert!(browser.on_key(a, ctrl(VK_T)));
        // A link opened from b opens as b's persona, whichever tab shows.
        assert!(browser.on_key(a, ctrl(VK_1)));
        fake.script([EngineEvent::OpenRequested {
            opener: b,
            url: "d".into(),
            background: true,
        }]);
        fake.replay(&browser);
        let newtab = pages::NEW_TAB_URL;
        assert_eq!(
            created(&fake),
            [
                pair(newtab, &work.id),
                pair(newtab, &me),
                pair("d", &work.id)
            ]
        );
        browser.flush();
        let personas: Vec<_> = db
            .store()
            .session()
            .unwrap()
            .remove(0)
            .tabs
            .into_iter()
            .map(|t| t.persona)
            .collect();
        let w = work.id.clone();
        // d, b's link, right after b, in b's trail.
        assert_eq!(personas, [&me, &w, &w, &me, &w, &w, &me].map(String::clone));
    }

    #[test]
    fn the_switcher_moves_a_tab_to_another_persona_or_opens_its_page_as_one() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let work =
            Persona::new(&identity, Some("Work"), false, std::slice::from_ref(&first)).unwrap();
        let db = TempDb::new("switcher");
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["a".into(), "b".into()],
            personas: vec![first.clone(), work.clone()],
            identity: Some(identity),
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        let as_persona = |url: &str, persona: &Persona| ViewOptions {
            persona: persona.id.clone(),
            identity: persona.carried(),
            ..tab(url)
        };

        // A shows. Moved to Work: the same page loads as Work in a new, hidden view (so the
        // window never runs out of tabs), and A's view closes (its page may still ask to stay)...
        rpc(&browser, "persona", json!({ "persona": work.id }));
        let c = ViewId(4);
        assert_eq!(
            commands(&fake),
            [
                Call::CreateView {
                    view: c,
                    opts: as_persona("a", &work)
                },
                Call::CloseView(A),
            ]
        );
        // ...and once A is gone, the new view takes its place, and shows.
        fake.script([
            EngineEvent::LoadingChanged {
                view: c,
                loading: false,
                can_go_back: false,
                can_go_forward: false,
            },
            EngineEvent::ViewClosed {
                view: A,
                with_window: false,
            },
        ]);
        fake.replay(&browser);
        assert_eq!(commands(&fake), [Call::SetVisible(c, true), Call::Focus(c)]);
        let state =
            serde_json::from_slice::<Value>(&rpc(&browser, "ready", json!({})).body).unwrap();
        assert_eq!(state["tabs"][0]["id"], 4);
        assert_eq!(
            state["tabs"][0]["loading"], false,
            "what it heard while it waited"
        );
        assert_eq!(state["tabs"][0]["persona"], work.id.as_str());
        assert_eq!(state["personas"][1]["label"], "Work");

        // Shift-click: the page opens as the other persona in a new tab.
        rpc(
            &browser,
            "persona",
            json!({ "persona": first.id, "newTab": true }),
        );
        let d = ViewId(5);
        assert_eq!(
            commands(&fake),
            [
                Call::CreateView {
                    view: d,
                    opts: as_persona("a", &first)
                },
                Call::SetVisible(d, true),
                Call::Focus(d),
                Call::SetVisible(c, false),
            ]
        );

        // No such persona: nothing happens.
        let refused = rpc(&browser, "persona", json!({ "persona": "nobody" }));
        assert!(String::from_utf8_lossy(&refused.body).contains("error"));
        assert!(commands(&fake).is_empty());

        // "Sign in with another account": a new persona, kept, and the tab moves to it.
        rpc(&browser, "newPersona", json!({}));
        let calls = commands(&fake);
        assert_eq!(calls.last(), Some(&Call::CloseView(d)));
        browser.flush();
        let kept = db.store().personas().unwrap();
        assert_eq!(kept.len(), 1, "only the new one was saved here");
        assert!(matches!(&calls[0], Call::CreateView { opts, .. } if opts.persona == kept[0].id));
    }

    /// Settings › Personas (D158): a regular persona's identity is edited, checked and kept;
    /// a burner's is not editable; tabs opened afterwards carry the new one.
    #[test]
    fn settings_edits_a_personas_identity_checked_and_kept_but_never_a_burners() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let me = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("persona-edit");
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["a".into()],
            personas: vec![me.clone()],
            identity: Some(identity),
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let ask = |command: &str, body: Value| {
            let request = settings_request(command, body, "renegade://settings/", true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        rpc(&browser, "newPersona", json!({ "burner": true }));
        let listed = ask("personas", json!({}));
        assert_eq!(listed["personas"].as_array().unwrap().len(), 1, "no burner");
        assert_eq!(
            listed["personas"][0]["character"]["name"],
            me.character.name.as_str()
        );

        let mut edited = ask("drawCharacter", json!({}))["character"].clone();
        edited["name"] = json!("Ada Lovelace");
        edited["home"]["latitude"] = json!(-39.1);
        edited["home"]["longitude"] = json!(175.6);
        edited["home"]["timeZone"] = json!("Europe/London");
        let refused = ask(
            "setCharacter",
            json!({ "persona": me.id, "character": edited }),
        );
        assert!(refused["error"].as_str().unwrap().contains("time zone"));
        edited["home"]["timeZone"] = json!("Pacific/Auckland");
        let burner = browser.state.lock().unwrap().personas[1].id.clone();
        let refused = ask(
            "setCharacter",
            json!({ "persona": burner, "character": edited }),
        );
        assert!(refused["error"].is_string(), "a burner stays as drawn");
        let refused = ask(
            "setCharacter",
            json!({ "persona": me.id, "character": edited, "symbol": "ab" }),
        );
        assert!(refused["error"].as_str().unwrap().contains("symbol"));
        let saved = ask(
            "setCharacter",
            json!({ "persona": me.id, "character": edited, "symbol": "🦊" }),
        );
        assert_eq!(saved["ok"], true);
        assert_eq!(ask("personas", json!({}))["personas"][0]["symbol"], "🦊");

        browser.flush();
        let kept = db.store().personas().unwrap();
        let kept = Persona::from_stored(kept[0].clone()).unwrap();
        assert_eq!(kept.character.name, "Ada Lovelace");
        assert_eq!(kept.character.home.time_zone, "Pacific/Auckland");
        assert_eq!(kept.symbol, "🦊");
        assert_eq!(
            kept.seed, me.seed,
            "the same persona, the same site devices"
        );
        let carried = browser.state.lock().unwrap().personas[0].carried();
        assert!(
            carried.contains("175.6"),
            "tabs opened now carry the new home"
        );
    }

    /// Triage with AI: tabs of one topic on three sites are proposed as a group under the
    /// model's name; applied, the trail takes the name; undone, it goes.
    #[test]
    fn triage_groups_a_topic_under_the_models_name() {
        let saved = |url: &str| SavedTab {
            url: url.into(),
            title: format!("{url} compression"),
            persona: renegade_personas::FIRST.into(),
            last_viewed: now(),
            ..SavedTab::default()
        };
        let config = json!({
            "mode": "local",
            "base": crate::ai::tests::embedder(),
            "roles": { "embed": "e", "fast": "f" },
        });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let mut ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        ai.load_index(Vec::new());
        let fake = FakeEngine::new();
        let mut cats = saved("https://cats.example/");
        cats.title = "Cats".into();
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: vec![
                    saved("https://a.example/zstd"),
                    saved("https://b.example/brotli"),
                    saved("https://c.example/xz"),
                    cats,
                ],
                active: 3,
                ..Session::default()
            }],
            ai,
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(
            &browser,
            "suggest",
            json!({ "text": "> triage", "anchor": {} }),
        );
        rpc(&browser, "go", json!({ "text": "> triage", "row": 0 }));
        let begun = std::time::Instant::now();
        let topic = loop {
            fake.script([EngineEvent::Woken]);
            fake.replay(&browser);
            let state = rpc_json(&browser, "ready", json!({}));
            let proposals = state["triage"]["proposals"].as_array().unwrap().clone();
            let named = proposals
                .into_iter()
                .find(|p| p["text"] == "Group these 3 tabs: Compression tools");
            if let Some(named) = named {
                break named["key"].as_str().unwrap().to_owned();
            }
            assert!(
                begun.elapsed() < std::time::Duration::from_secs(5),
                "no named topic"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let views: Vec<u64> = (rpc_json(&browser, "ready", json!({}))["tabs"]
            .as_array()
            .unwrap()
            .iter())
        .map(|t| t["id"].as_u64().unwrap())
        .collect();
        assert_eq!(topic, format!("topic:{}", views[0]));
        rpc(&browser, "triage", json!({ "key": topic }));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["groups"][0]["name"], "Compression tools");
        assert_eq!(state["groups"][0]["size"], 3);
        // Grouped, it is not proposed again.
        let proposals = state["triage"]["proposals"].as_array().unwrap();
        assert!(proposals.iter().all(|p| p["key"] != topic.as_str()));
        rpc(&browser, "triageUndo", json!({}));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["groups"], json!([]));
    }

    /// The page gist (D144): asked of a tab's agent and embedded when the history keeps the
    /// page; never asked of a burner's tab, nor taken from one.
    #[test]
    fn a_pages_gist_is_asked_for_and_embedded_but_never_in_a_burner() {
        let config = json!({
            "mode": "local",
            "base": crate::ai::tests::embedder(),
            "roles": { "embed": "e" },
        });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let mut ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        ai.load_index(Vec::new());
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let fake = FakeEngine::new();
        let start = Start {
            ai,
            personas: vec![Persona::new(&identity, Some("Me"), false, &[]).unwrap()],
            identity: Some(identity),
            ..with_urls(&["a"])
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let page = "https://www.news.example/story";
        let first = renegade_personas::FIRST;
        (browser.state.lock().unwrap().history).imported(page, "Harbour", first, 1_000, now());
        let main = frame("main", page);
        let begun = json!({ "t": "start" }).to_string();
        let asked = |view: ViewId| {
            let answer = browser.on_agent_message(view, &main, &begun).unwrap();
            serde_json::from_str::<Value>(&answer).unwrap()["gist"].clone()
        };
        let read = json!({ "t": "health", "text": 4000, "gist": "All about compression." });
        let gisted = |browser: &Browser<FakeEngine>| browser.state.lock().unwrap().ai.gisted(page);
        // A burner's tab: not asked, and what it says anyway is not taken.
        assert!(browser.on_key(
            A,
            Key {
                shift: true,
                ..ctrl(VK_N)
            }
        ));
        let state = rpc_json(&browser, "ready", json!({}));
        let burner = ViewId(
            state["tabs"].as_array().unwrap().last().unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        assert_eq!(asked(burner), Value::Null);
        browser.on_agent_message(burner, &main, &read.to_string());
        assert!(!gisted(&browser));
        // A persona's tab: asked, and its page embedded with the gist.
        assert_eq!(asked(A), json!(true));
        browser.on_agent_message(A, &main, &read.to_string());
        assert!(gisted(&browser));
    }

    #[test]
    fn triage_put_away_stays_away_until_it_has_something_new() {
        let mut urls: Vec<String> = (0..26).map(|i| format!("https://s{i}.example/")).collect();
        urls[1] = urls[0].clone();
        let tabs = urls.iter().map(|url| SavedTab {
            url: url.clone(),
            persona: renegade_personas::FIRST.into(),
            last_viewed: now(),
            ..SavedTab::default()
        });
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: tabs.collect(),
                active: 0,
                ..Session::default()
            }],
            ..Start::default()
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["triage"]["proposals"][0]["key"], "duplicates");
        rpc(&browser, "triageClose", json!({}));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["triage"],
            Value::Null
        );
        // Three tabs on one site, in three trails: a new proposal, and the sheet is back.
        let ids: Vec<u64> = (state["tabs"].as_array().unwrap().iter())
            .map(|t| t["id"].as_u64().unwrap())
            .collect();
        for (n, id) in ids[2..5].iter().enumerate() {
            fake.script([EngineEvent::AddressChanged {
                view: ViewId(*id),
                url: format!("https://git.example/{n}"),
            }]);
        }
        fake.replay(&browser);
        let keys = rpc_json(&browser, "ready", json!({}))["triage"]["proposals"].to_string();
        assert!(keys.contains("group:git.example"), "{keys}");
    }

    #[test]
    fn triage_proposals_apply_and_undo() {
        let day = DAY_MS;
        let saved = |url: &str, ago: i64, parent: Option<usize>| SavedTab {
            url: url.into(),
            title: String::new(),
            persona: renegade_personas::FIRST.into(),
            parent,
            last_viewed: now() - ago,
            ..SavedTab::default()
        };
        let fake = FakeEngine::new();
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: vec![
                    saved("https://a.example/x", 0, None),
                    saved("https://a.example/x", day, None),
                    saved("https://old.example/", 9 * day, None),
                    saved("https://git.example/1", 0, None),
                    saved("https://git.example/2", 0, None),
                    saved("https://git.example/3", 0, None),
                    saved("https://trip.example/1", 4 * day, None),
                    saved("https://trip.example/2", 4 * day, Some(6)),
                ],
                active: 0,
                ..Session::default()
            }],
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // Eight tabs: no sheet until asked for.
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["triage"],
            Value::Null
        );
        rpc(
            &browser,
            "suggest",
            json!({ "text": "> triage", "anchor": {} }),
        );
        rpc(&browser, "go", json!({ "text": "> triage", "row": 0 }));
        let state = rpc_json(&browser, "ready", json!({}));
        let views: Vec<u64> = (state["tabs"].as_array().unwrap().iter())
            .map(|t| t["id"].as_u64().unwrap())
            .collect();
        let keys: Vec<String> = (state["triage"]["proposals"].as_array().unwrap().iter())
            .map(|p| p["key"].as_str().unwrap().to_owned())
            .collect();
        let trip = views[6];
        assert_eq!(
            keys,
            [
                "duplicates".to_owned(),
                "stale".into(),
                "group:git.example".into(),
                format!("save:{trip}")
            ]
        );
        let count = |b: &Browser<FakeEngine>| {
            rpc_json(b, "ready", json!({}))["tabs"]
                .as_array()
                .unwrap()
                .len()
        };
        let close = |view: u64| {
            fake.script([EngineEvent::ViewClosed {
                view: ViewId(view),
                with_window: false,
            }]);
            fake.replay(&browser);
        };
        let apply = |key: &str| {
            fake.take_calls();
            rpc(&browser, "triage", json!({ "key": key }));
            let closed: Vec<u64> = (fake.take_calls().into_iter())
                .filter_map(|c| match c {
                    Call::CloseView(v) => Some(v.0),
                    _ => None,
                })
                .collect();
            closed
        };
        let undo = || {
            assert!(rpc_json(&browser, "ready", json!({}))["triage"]["undo"].is_string());
            rpc(&browser, "triageUndo", json!({}));
        };
        // Duplicates: the one viewed less recently closes, not to the shelf; undo reopens it.
        assert_eq!(apply("duplicates"), [views[1]]);
        close(views[1]);
        assert_eq!(rpc_json(&browser, "ready", json!({}))["shelf"], json!([]));
        undo();
        assert_eq!(count(&browser), 8);
        // Stale: to the shelf; undo puts it back and empties the shelf.
        assert_eq!(apply("stale"), [views[2]]);
        close(views[2]);
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["shelf"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        undo();
        assert_eq!(rpc_json(&browser, "ready", json!({}))["shelf"], json!([]));
        assert_eq!(count(&browser), 8);
        // Group: a group named after the place; undo restores each tab's place.
        let before = tree(&fake, &browser);
        apply("group:git.example");
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["groups"][0]["name"], "git.example");
        let group = &state["groups"][0]["id"];
        let in_group = |v: u64| {
            state["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["id"] == v && &t["group"] == group)
        };
        assert!(in_group(views[4]) && in_group(views[5]));
        undo();
        assert_eq!(tree(&fake, &browser), before);
        assert_eq!(rpc_json(&browser, "ready", json!({}))["groups"], json!([]));
        // Save: the trail untouched for days becomes a session; undo reopens it, no session left.
        let mut closed = apply(&format!("save:{trip}"));
        closed.sort_unstable();
        assert_eq!(closed, [views[6], views[7]]);
        close(views[6]);
        close(views[7]);
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["sessions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        undo();
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["sessions"], json!([]));
        assert_eq!(state["tabs"].as_array().unwrap().len(), count(&browser));
        assert!(
            state["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["url"] == "https://trip.example/2")
        );
        // Put away: no sheet.
        rpc(&browser, "triageClose", json!({}));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["triage"],
            Value::Null
        );
    }

    #[test]
    fn a_burners_trail_is_never_saved_as_a_session_nor_shelved() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("burner-sessions");
        let fake = FakeEngine::new();
        let config = json!({ "mode": "local", "base": "http://127.0.0.1:9/v1", "roles": {} });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        let start = Start {
            urls: vec!["https://a.example/".into()],
            personas: vec![first],
            identity: Some(identity),
            ai,
            ..Start::default()
        };
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        // A burner tab, and a link from it: a burner's trail of two.
        fake.take_calls();
        let body = json!({ "burner": true, "newTab": true });
        rpc(&browser, "newPersona", body);
        let burner = (fake.take_calls().into_iter())
            .find_map(|c| match c {
                Call::CreateView { view, opts } if opts.burner => Some(view),
                _ => None,
            })
            .expect("a burner tab");
        fake.script([EngineEvent::OpenRequested {
            opener: burner,
            url: "https://secret.example/".into(),
            background: true,
        }]);
        fake.replay(&browser);
        // Forge, with AI on: no button for a burner's tab, and refused there.
        fake.script([EngineEvent::AddressChanged {
            view: burner,
            url: "https://secret.example/".into(),
        }]);
        fake.replay(&browser);
        rpc(&browser, "select", json!({ "id": burner.0 }));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["forge"], Value::Null);
        fake.take_calls();
        assert_eq!(
            rpc_json(&browser, "forge", json!({}))["error"],
            "not in a burner tab"
        );
        assert!(
            !fake
                .take_calls()
                .iter()
                .any(|c| matches!(c, Call::PageSource { .. }))
        );
        // Save and close: nothing saved, nothing closed.
        fake.take_calls();
        rpc(&browser, "saveTrail", json!({ "id": burner.0 }));
        assert!(
            !fake
                .take_calls()
                .iter()
                .any(|c| matches!(c, Call::CloseView(_)))
        );
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["sessions"],
            json!([])
        );
        // Closed by hand: not on the shelf either.
        fake.script([EngineEvent::ViewClosed {
            view: burner,
            with_window: false,
        }]);
        fake.replay(&browser);
        assert_eq!(rpc_json(&browser, "ready", json!({}))["shelf"], json!([]));
        browser.flush();
        assert!(db.store().named_sessions().unwrap().is_empty());
        assert!(db.store().shelf().unwrap().is_empty());
    }

    #[test]
    fn a_burner_lives_in_memory_is_never_saved_and_goes_with_its_last_tab() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("burners");
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["a".into()],
            personas: vec![first],
            identity: Some(identity),
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        let state = |browser: &Browser<FakeEngine>| {
            serde_json::from_slice::<Value>(&rpc(browser, "ready", json!({})).body).unwrap()
        };
        let created = |fake: &FakeEngine| -> Vec<ViewOptions> {
            fake.take_calls()
                .into_iter()
                .filter_map(|call| match call {
                    Call::CreateView { opts, .. } => Some(opts),
                    _ => None,
                })
                .collect()
        };

        // "Open in a burner": an in-memory persona, the tab moved to it.
        rpc(&browser, "newPersona", json!({ "burner": true }));
        // Its page starts loading while A's view is still closing.
        fake.script([
            EngineEvent::AddressChanged {
                view: ViewId(3),
                url: "https://burner.example/first".into(),
            },
            EngineEvent::ViewClosed {
                view: A,
                with_window: false,
            },
        ]);
        fake.replay(&browser);
        let moved = created(&fake);
        assert_eq!(moved.len(), 1);
        assert!(moved[0].burner && moved[0].url == "a");
        let burner = moved[0].persona.clone();
        assert_eq!(state(&browser)["personas"][1]["burner"], true);
        // A new tab from it is the same burner.
        let (b, c) = (ViewId(3), ViewId(4));
        assert!(browser.on_key(b, ctrl(VK_T)));
        let opened = created(&fake);
        assert!(opened[0].burner && opened[0].persona == burner);
        // Ctrl+Shift+N: a new tab page in a burner of its own.
        assert!(browser.on_key(
            c,
            Key {
                shift: true,
                ..ctrl(VK_N)
            }
        ));
        let own = created(&fake);
        assert!(own[0].burner && own[0].persona != burner);
        assert_eq!(own[0].url, "renegade://newtab/");
        fake.script([EngineEvent::ViewClosed {
            view: ViewId(5),
            with_window: false,
        }]);
        fake.replay(&browser);

        // Neither the burner nor its tabs nor what they showed reach the disk.
        fake.script([
            EngineEvent::AddressChanged {
                view: b,
                url: "https://burner.example/secret".into(),
            },
            EngineEvent::TitleChanged {
                view: b,
                title: "Secret".into(),
            },
        ]);
        fake.replay(&browser);
        browser.flush();
        let store = db.store();
        assert!(store.personas().unwrap().is_empty());
        let saved = store
            .session()
            .unwrap()
            .into_iter()
            .flat_map(|s| s.tabs)
            .collect::<Vec<_>>();
        assert!(saved.is_empty(), "{saved:?}");
        assert!(store.history().unwrap().urls.is_empty(), "no history");

        // Its last tab closed, the burner is gone.
        fake.script([EngineEvent::ViewClosed {
            view: b,
            with_window: false,
        }]);
        fake.replay(&browser);
        assert_eq!(state(&browser)["personas"].as_array().unwrap().len(), 2);
        fake.script([EngineEvent::ViewClosed {
            view: c,
            with_window: false,
        }]);
        fake.replay(&browser);
        assert_eq!(state(&browser)["personas"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn truth_mode_tells_one_site_the_real_device_for_one_persona_and_is_remembered() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let me = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("truth");
        let start = |truths| Start {
            urls: vec!["https://www.speedtest.net/".into()],
            personas: vec![me.clone()],
            identity: None,
            persona_truths: truths,
            ..Start::default()
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start(vec![]),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        let card = |browser: &Browser<FakeEngine>| {
            let state = rpc(browser, "ready", json!({})).body;
            serde_json::from_slice::<Value>(&state).unwrap()["identity"].clone()
        };
        let told = renegade_personas::SiteIdentity::new(&me.carried(), "speedtest.net").unwrap();
        // A site the pack names: the card offers truth mode, which is not on.
        assert_eq!(card(&browser)["offer"], true);
        assert_eq!(card(&browser)["truth"], Value::Null);

        rpc(&browser, "truth", json!({ "scope": "hardware" }));
        let calls = fake.take_calls();
        let state = calls.iter().find_map(|c| match c {
            Call::PageState(state) => Some(state.clone()),
            _ => None,
        });
        // Every renderer hears it (the engine's overrides function is given the same tags:
        // `identity::told_truth`, a process-wide list other tests' browsers set too).
        let state = state.unwrap();
        assert!(crate::identity::state_truth(&state, &told));
        assert!(calls.contains(&Call::Nav(A, Nav::ReloadFresh)));
        assert_eq!(
            (card(&browser)["truth"].as_str(), &card(&browser)["offer"]),
            (Some("hardware"), &json!(false))
        );
        assert_eq!(card(&browser)["gpu"], Value::Null, "the real card");
        // Another persona on the same site still lies.
        let other = Persona::new(&identity, None, false, std::slice::from_ref(&me)).unwrap();
        let other = renegade_personas::SiteIdentity::new(&other.carried(), "speedtest.net");
        assert!(!crate::identity::state_truth(&state, &other.unwrap()));
        // Another scope replaces it, and is kept for the next start.
        assert!(rpc(&browser, "truth", json!({ "scope": "everything" })).status == 200);
        browser.flush();
        let rows = db.store().persona_truths().unwrap();
        assert_eq!((rows.len(), rows[0].scope.as_str()), (1, "everything"));
        let fake = FakeEngine::new();
        let again = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start(rows),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&again);
        assert!(
            fake.take_calls()
                .iter()
                .any(|c| matches!(c, Call::PageState(s) if s.contains("truth")))
        );
        assert_eq!(card(&again)["truth"], "everything");
        // Off again.
        fake.take_calls();
        rpc(&again, "truth", json!({ "scope": null }));
        let off = fake.take_calls().into_iter().find_map(|c| match c {
            Call::PageState(state) => Some(state),
            _ => None,
        });
        assert!(!crate::identity::state_truth(&off.unwrap(), &told));
        assert_eq!(card(&again)["truth"], Value::Null);
        again.flush();
        assert!(db.store().persona_truths().unwrap().is_empty());
    }

    #[test]
    fn a_pages_location_question_is_answered_with_the_place_the_truth_or_no() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let me = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("location");
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["https://maps.example/".into()],
            personas: vec![me.clone()],
            persona_truths: vec![PersonaTruth {
                persona: me.id.clone(),
                site: "maps.example".into(),
                scope: "hardware".into(),
            }],
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        let asked = |browser: &Browser<FakeEngine>| {
            let state = rpc(browser, "ready", json!({})).body;
            serde_json::from_slice::<Value>(&state).unwrap()["tabs"][0]["asked"].clone()
        };
        let ask = |id| EngineEvent::PermissionAsked {
            view: A,
            id,
            origin: "https://www.maps.example".into(),
            asked: renegade_engine::Asked::Location,
        };
        let answered = |fake: &FakeEngine| {
            fake.take_calls().into_iter().find_map(|c| match c {
                Call::AnswerPermission(id, answer) => Some((id, answer)),
                _ => None,
            })
        };
        // Asked: the shell shows the site; the place is sent.
        fake.script([ask(7)]);
        fake.replay(&browser);
        assert_eq!(asked(&browser), "maps.example");
        rpc(&browser, "answerLocation", json!({ "answer": "place" }));
        assert_eq!(answered(&fake), Some((7, Answer::Allow)));
        assert_eq!(asked(&browser), Value::Null);
        // A question that went away with its page.
        fake.script([ask(8), EngineEvent::PermissionGone { view: A, id: 8 }]);
        fake.replay(&browser);
        assert_eq!(asked(&browser), Value::Null);
        // No.
        fake.script([ask(9)]);
        fake.replay(&browser);
        rpc(&browser, "answerLocation", json!({ "answer": "block" }));
        assert_eq!(answered(&fake), Some((9, Answer::Deny)));
        // The real location: truth mode for the location, with the hardware it had.
        fake.script([ask(10)]);
        fake.replay(&browser);
        rpc(&browser, "answerLocation", json!({ "answer": "real" }));
        assert_eq!(answered(&fake), Some((10, Answer::Allow)));
        browser.flush();
        let rows = db.store().persona_truths().unwrap();
        assert_eq!(rows[0].scope, "everything");
        let refused = rpc(&browser, "answerLocation", json!({ "answer": "place" }));
        assert!(String::from_utf8_lossy(&refused.body).contains("no question"));
    }

    #[test]
    fn a_site_passed_through_unused_is_noted_then_cleared_after_the_grace_period() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let me = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("bounce");
        let fake = FakeEngine::new();
        let old = renegade_store::Bounce {
            persona: me.id.clone(),
            site: "old.example".into(),
            touched: 0,
            bounced: now() - crate::bounce::GRACE_MS - 1,
            origin: "https://t.old.example".into(),
        };
        let start = Start {
            urls: vec!["https://news.example/".into()],
            personas: vec![me.clone()],
            bounces: vec![old],
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        let browse = |url: &str, redirect, gesture| EngineEvent::Browsing {
            view: A,
            url: url.into(),
            redirect,
            gesture,
        };
        // The first page; then a tracker's redirect on the way to a shop.
        fake.script([
            browse("https://news.example/", false, false),
            browse("https://t.tracker.example/r?u=shop", false, true),
            browse("https://www.shop.example/", true, false),
        ]);
        fake.replay(&browser);
        // The old record was due: its site's storage and cookies, through this tab.
        let clears: Vec<String> = fake
            .take_calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::DevTools {
                    view,
                    method,
                    params,
                    ..
                } if view == A => Some(format!("{method} {params}")),
                _ => None,
            })
            .collect();
        assert!(clears.iter().any(|c| c.starts_with("Storage.clearDataForOrigin") && c.contains("t.old.example")), "{clears:?}");
        assert!(
            clears.iter().any(|c| c.starts_with(scrub::LIST_COOKIES)),
            "{clears:?}"
        );
        // The tracker is noted, in the ledger of the page the tab lands on.
        fake.script([EngineEvent::PageStarted { view: A }]);
        fake.replay(&browser);
        assert!(panel_rules(&browser).contains(&crate::bounce::ledger("tracker.example")));
        browser.flush();
        let rows = db.store().bounces().unwrap();
        let row = |site: &str| rows.iter().find(|r| r.site == site).unwrap().clone();
        assert!(row("tracker.example").bounced > 0);
        assert_eq!(row("tracker.example").origin, "https://t.tracker.example");
        assert_eq!(row("old.example").bounced, 0, "cleared, no longer due");
        // A site the user used is not noted when passed through.
        fake.script([browse("https://used.example/", false, true)]);
        fake.replay(&browser);
        browser.on_agent_message(
            A,
            &Frame {
                main: true,
                url: "https://used.example/".into(),
                ..Default::default()
            },
            r#"{"t":"touched"}"#,
        );
        fake.script([
            browse("https://www.shop.example/", false, true),
            browse("https://used.example/again", false, false),
            browse("https://news.example/", false, false),
        ]);
        fake.replay(&browser);
        browser.flush();
        let used = db
            .store()
            .bounces()
            .unwrap()
            .into_iter()
            .find(|r| r.site == "used.example")
            .unwrap();
        assert!(used.touched > 0 && used.bounced == 0, "{used:?}");
        // A silent sign-on through a sign-in provider is not noted (the identity pack's list).
        fake.script([
            browse("https://app.example/", false, true),
            browse("https://accounts.google.com/o/oauth2/auth", false, true),
            browse("https://app.example/callback", true, false),
        ]);
        fake.replay(&browser);
        browser.flush();
        let rows = db.store().bounces().unwrap();
        assert!(rows.iter().all(|r| r.site != "google.com"), "{rows:?}");
    }

    #[test]
    fn a_login_the_vault_saves_names_the_account_before_any_page_hint() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let hints =
            AccountHints::from_json(include_str!("../../../packs/identity/accounts.json")).unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let vault = renegade_vault::Vault::open(
            std::path::Path::new(":memory:"),
            &renegade_vault::MemoryKeystore::default(),
        )
        .unwrap();
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["https://github.com/login".into()],
            personas: vec![first.clone()],
            identity: Some(identity),
            account_hints: hints,
            logins: Logins::new(Some(vault), Vec::new()),
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let view = browser.lock().tabs[0].view;
        let page = "https://github.com/login";
        let main = Frame {
            id: "main".into(),
            url: page.into(),
            main: true,
            page: page.into(),
        };
        let submit = r#"{"t":"vault.submit","username":"octo-vault","password":"pw"}"#;
        browser.on_agent_message(view, &main, submit);
        browser.on_event(EngineEvent::PageStarted { view });
        browser.on_agent_message(view, &main, r#"{"t":"vault.settled","password":false}"#);
        rpc(&browser, "login", json!({ "choice": "save" }));
        let state = |browser: &Browser<FakeEngine>| {
            serde_json::from_slice::<Value>(&rpc(browser, "ready", json!({})).body).unwrap()
        };
        assert_eq!(state(&browser)["tabs"][0]["account"], "octo-vault");

        // The page then names another: the vault's stays.
        fake.take_calls();
        fake.script([EngineEvent::LoadingChanged {
            view,
            loading: false,
            can_go_back: false,
            can_go_forward: false,
        }]);
        fake.replay(&browser);
        let id = (fake.take_calls().into_iter())
            .find_map(|call| match call {
                Call::PageSource { id, .. } => Some(id),
                _ => None,
            })
            .unwrap();
        let html = r#"<meta name="user-login" content="octocat">"#;
        fake.script([EngineEvent::PageSource {
            id,
            html: Some(html.into()),
        }]);
        fake.replay(&browser);
        assert_eq!(state(&browser)["accounts"][&first.id], "octo-vault");
    }

    #[test]
    fn the_account_a_page_names_shows_is_kept_and_names_a_new_persona() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let hints =
            AccountHints::from_json(include_str!("../../../packs/identity/accounts.json")).unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("accounts");
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["https://github.com/".into(), "https://example.com/".into()],
            personas: vec![first.clone()],
            identity: Some(identity),
            account_hints: hints,
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        let loaded = |view: ViewId| EngineEvent::LoadingChanged {
            view,
            loading: false,
            can_go_back: false,
            can_go_forward: false,
        };
        let reads = |fake: &FakeEngine| -> Vec<(u64, ViewId)> {
            fake.take_calls()
                .into_iter()
                .filter_map(|call| match call {
                    Call::PageSource { id, view } => Some((id, view)),
                    _ => None,
                })
                .collect()
        };
        let page = |login: &str| Some(format!(r#"<meta name="user-login" content="{login}">"#));
        let state = |browser: &Browser<FakeEngine>| {
            serde_json::from_slice::<Value>(&rpc(browser, "ready", json!({})).body).unwrap()
        };

        // Only a site the pack knows is read, once its page has loaded.
        fake.script([loaded(B), loaded(A)]);
        fake.replay(&browser);
        let read = reads(&fake);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].1, A);
        fake.script([EngineEvent::PageSource {
            id: read[0].0,
            html: page("octocat"),
        }]);
        fake.replay(&browser);
        let now = state(&browser);
        assert_eq!(now["tabs"][0]["account"], "octocat");
        assert_eq!(now["accounts"][&first.id], "octocat");

        // "Sign in with another account": the new persona takes the account's name.
        rpc(&browser, "newPersona", json!({}));
        let moved = fake
            .take_calls()
            .into_iter()
            .find_map(|call| match call {
                Call::CreateView { view, .. } => Some(view),
                _ => None,
            })
            .unwrap();
        fake.script([
            EngineEvent::ViewClosed {
                view: A,
                with_window: false,
            },
            loaded(moved),
        ]);
        fake.replay(&browser);
        let read = reads(&fake);
        fake.script([EngineEvent::PageSource {
            id: read[0].0,
            html: page("hubot"),
        }]);
        fake.replay(&browser);
        let now = state(&browser);
        assert_eq!(now["personas"][1]["label"], "hubot");
        assert_eq!(now["tabs"][0]["account"], "hubot");

        // Both kept, with the new persona's name.
        browser.flush();
        let store = db.store();
        let rows: Vec<_> = store
            .persona_sites()
            .unwrap()
            .into_iter()
            .map(|row| (row.site, row.account))
            .collect();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|(site, _)| site == "github.com"));
        assert_eq!(store.personas().unwrap()[0].label, "hubot");
    }

    #[test]
    fn a_focus_change_alone_does_not_redraw_the_shell() {
        // The owner's double clicks: every focus change pushed the whole state, and the shell
        // rebuilt its tab list under the mouse between button down and button up.
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        fake.script([
            EngineEvent::FocusChanged(Some(SHELL)),
            EngineEvent::FocusChanged(Some(A)),
            EngineEvent::FocusChanged(None),
        ]);
        fake.replay(&browser);
        assert_eq!(
            pushed(&fake),
            [json!({ "type": "blur" }), json!({ "type": "blur" })]
        );
        // A change is sent once, and not again until something else changes.
        fake.script([
            EngineEvent::TitleChanged {
                view: A,
                title: "t".into(),
            },
            EngineEvent::TitleChanged {
                view: A,
                title: "t".into(),
            },
        ]);
        fake.replay(&browser);
        assert_eq!(pushed(&fake).len(), 1);
    }

    #[test]
    fn a_click_on_the_address_bar_gives_the_shell_the_keyboard() {
        let (fake, browser) = started();
        rpc(&browser, "focusShell", json!({}));
        assert_eq!(commands(&fake), [Call::Focus(SHELL)]);
    }

    #[test]
    fn the_shell_hears_the_state_once_it_is_ready() {
        let (fake, browser) = started();
        fake.script([EngineEvent::TitleChanged {
            view: A,
            title: "not yet".into(),
        }]);
        fake.replay(&browser);
        assert!(pushed(&fake).is_empty());
        let reply = rpc(&browser, "ready", json!({}));
        let state: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(state["tabs"][0]["title"], "not yet");
        let evil = "a\"b\\c</script>\u{2028}');alert(1)//";
        fake.script([
            EngineEvent::TitleChanged {
                view: B,
                title: evil.into(),
            },
            EngineEvent::AddressChanged {
                view: B,
                url: "https://b.test/".into(),
            },
            EngineEvent::LoadingChanged {
                view: B,
                loading: false,
                can_go_back: true,
                can_go_forward: false,
            },
        ]);
        fake.replay(&browser);
        let last = pushed(&fake).pop().unwrap();
        assert_eq!(last["type"], "state");
        assert_eq!(
            last["tabs"][1],
            json!({
                "id": B.0, "title": evil, "url": "https://b.test/", "loading": false,
                "canGoBack": true, "canGoForward": false, "active": false, "zoom": 100,
                "blocked": 0, "hidden": 0, "banner": null, "persona": "tabs", "account": null,
                "pinned": false, "muted": false, "stale": false, "depth": 0, "parent": null, "root": B.0, "group": null, "asked": null, "icon": null,
            })
        );
    }

    #[test]
    fn a_pages_icon_shows_on_its_tab_and_every_tab_of_its_host() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        fake.script([
            EngineEvent::AddressChanged {
                view: B,
                url: "https://b.test/x".into(),
            },
            EngineEvent::FaviconChanged {
                view: B,
                png: vec![9, 9],
            },
        ]);
        fake.replay(&browser);
        let last = pushed(&fake).pop().unwrap();
        assert_eq!(last["tabs"][1]["icon"], "favicon/b.test?1");
        assert_eq!(last["tabs"][0]["icon"], Value::Null);
        let get = |url: &str, from_shell: bool| {
            browser.on_page_request(PageRequest {
                url: url.into(),
                method: "GET".into(),
                from_shell,
                ..PageRequest::default()
            })
        };
        let icon = get("renegade://shell/favicon/b.test", true);
        assert_eq!(
            (icon.status, icon.mime.as_str(), icon.body),
            (200, "image/png", vec![9, 9])
        );
        assert_eq!(get("renegade://shell/favicon/a.test", true).status, 404);
        assert_eq!(get("renegade://newtab/favicon/b.test", false).status, 404);
    }

    #[test]
    fn pages_go_only_where_they_may() {
        let (_fake, browser) = started();
        let get = |url: &str, from_shell: bool| {
            browser
                .on_page_request(PageRequest {
                    url: url.into(),
                    method: "GET".into(),
                    body: Vec::new(),
                    from_shell,
                    ..PageRequest::default()
                })
                .status
        };
        assert_eq!(get("renegade://shell/", true), 200);
        assert_eq!(get("renegade://shell/", false), 403);
        assert_eq!(get("renegade://shell/rpc/ready", false), 403);
        assert_eq!(get("renegade://shell/rpc/ready", true), 405);
        assert_eq!(get("renegade://newtab/", false), 200);
        assert_eq!(get("renegade://test/", false), 200);
        assert_eq!(get("renegade://test/rpc/ready", false), 404);
        assert_eq!(get("renegade://nothing/", true), 404);
        assert_eq!(rpc(&browser, "nonsense", json!({})).status, 200);
    }

    #[test]
    fn settings_set_what_suggested_passwords_are_made_of() {
        let (_, browser) = started();
        let set = |body: Value| {
            let request = settings_request("setGenerator", body, "renegade://settings/", true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        let digits = json!({ "length": 12, "digits": true });
        assert_eq!(set(digits)["ok"], true);
        assert_eq!(
            set(json!({ "length": 7, "digits": true }))["ok"],
            Value::Null
        );
        assert_eq!(set(json!({ "length": 12 }))["ok"], Value::Null);
        let request = settings_request("get", json!({}), "renegade://settings/", true);
        let got: Value = serde_json::from_slice(&browser.on_page_request(request).body).unwrap();
        let expected = json!({ "length": 12, "lower": false, "upper": false, "digits": true, "symbols": false });
        assert_eq!(got["generator"], expected);
    }

    fn settings_request(
        command: &str,
        body: Value,
        frame_url: &str,
        main_frame: bool,
    ) -> PageRequest {
        PageRequest {
            url: format!("renegade://settings/rpc/{command}"),
            method: "POST".into(),
            body: body.to_string().into_bytes(),
            from_shell: false,
            window: ViewId::default(),
            frame_url: frame_url.into(),
            main_frame,
        }
    }

    #[test]
    fn saved_tabs_come_back_then_the_command_line_and_the_window_where_it_was() {
        let fake = FakeEngine::new();
        let window = renegade_store::WindowBounds {
            x: 50,
            y: 60,
            width: 900,
            height: 700,
            maximized: true,
            screen: Some([0, 0, 1920, 1080]),
            strip: Some(true),
            sidebar_width: Some(300),
        };
        let saved = |url: &str| SavedTab {
            url: url.into(),
            title: format!("{url} title"),
            persona: renegade_personas::FIRST.into(),
            ..SavedTab::default()
        };
        let start = Start {
            session: vec![Session {
                window: Some(window),
                tabs: vec![saved("a"), saved("b")],
                active: 1,
                ..Session::default()
            }],
            urls: vec!["c".into()],
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let calls = commands(&fake);
        let bounds = WindowBounds {
            x: 50,
            y: 60,
            width: 900,
            height: 700,
            maximized: true,
            screen: Some(Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            }),
        };
        assert!(matches!(&calls[0], Call::OpenWindow { bounds: Some(b), .. } if *b == bounds));
        let urls: Vec<_> = calls
            .iter()
            .filter_map(|c| match c {
                Call::CreateView { opts, .. } => Some(opts.url.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(urls, ["a", "b", "c"]);
        // The command line's first URL shows; the saved titles are there before the pages load.
        assert_eq!(
            calls[4..],
            [Call::SetVisible(ViewId(4), true), Call::Focus(ViewId(4))]
        );
        let state: Value = serde_json::from_slice(&rpc(&browser, "ready", json!({})).body).unwrap();
        assert_eq!(state["tabs"][1]["title"], "b title");
        // The window's own layout (D165), whatever Settings › Tabs says.
        assert_eq!(
            (state["strip"].as_bool(), state["sidebarWidth"].as_i64()),
            (Some(true), Some(300))
        );
        // Without a command line, the saved active tab shows.
        let fake = FakeEngine::new();
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: vec![saved("a"), saved("b")],
                active: 1,
                ..Session::default()
            }],
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        assert_eq!(
            commands(&fake)[3..],
            [Call::SetVisible(B, true), Call::Focus(B)]
        );
    }

    /// The tabs as the shell hears them: (id, depth, root, pinned), in order.
    fn tree(fake: &FakeEngine, browser: &Browser<FakeEngine>) -> Vec<(u64, u64, u64, bool)> {
        fake.take_calls();
        let state = rpc_json(browser, "ready", json!({}));
        let tabs = state["tabs"].as_array().unwrap().iter();
        tabs.map(|t| {
            let n = |k: &str| t[k].as_u64().unwrap();
            (n("id"), n("depth"), n("root"), t["pinned"] == true)
        })
        .collect()
    }

    #[test]
    fn a_closed_tab_goes_to_the_shelf_and_comes_back_in_its_trail() {
        let db = TempDb::new("shelf");
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/", "https://b.example/"]);
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        // A (2) opens C (4); C is closed: on the shelf, with its trail's name.
        fake.script([EngineEvent::OpenRequested {
            opener: A,
            url: "https://c.example/".into(),
            background: true,
        }]);
        fake.replay(&browser);
        let close = |view: ViewId, with_window: bool| {
            fake.script([EngineEvent::ViewClosed { view, with_window }]);
            fake.replay(&browser);
        };
        close(ViewId(4), false);
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(
            state["shelf"],
            json!([{ "id": 1, "url": "https://c.example/", "title": "", "trail": "a.example" }])
        );
        browser.flush();
        assert_eq!(db.store().shelf().unwrap().len(), 1);
        // The address bar finds it.
        let body = json!({ "text": "c.example", "anchor": {} });
        let reply = rpc_json(&browser, "suggest", body);
        assert_eq!(reply["rows"][0]["kind"], "shelf");
        // Put back: a new tab at its address, under A again, showing; gone from the shelf.
        fake.take_calls();
        rpc(&browser, "go", json!({ "text": "c.example", "row": 0 }));
        let made = fake.take_calls().into_iter().find_map(|call| match call {
            Call::CreateView { view, opts } => Some((view, opts.url)),
            _ => None,
        });
        let (view, url) = made.expect("a tab made");
        assert_eq!(url, "https://c.example/");
        let tree = tree(&fake, &browser);
        assert_eq!(tree[1], (view.0, 1, 2, false));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["shelf"], json!([]));
        browser.flush();
        assert!(db.store().shelf().unwrap().is_empty());
        // Tabs closed with the window are the session's, not the shelf's.
        close(B, true);
        assert_eq!(rpc_json(&browser, "ready", json!({}))["shelf"], json!([]));
        // At start, items older than the history keeps visits are gone.
        let old = ShelfItem {
            id: 7,
            url: "https://old.example/".into(),
            title: "Old".into(),
            persona: "tabs".into(),
            trail: None,
            shelved_at: 0,
            scroll: (0, 0),
        };
        let again = FakeEngine::new();
        let start = Start {
            shelf: vec![old],
            history_days: Some(90),
            ..with_urls(&["https://a.example/"])
        };
        let restored = Browser::new(again.clone(), engines(), memory(), start, no_lists());
        again.script([EngineEvent::Ready]);
        again.replay(&restored);
        assert_eq!(rpc_json(&restored, "ready", json!({}))["shelf"], json!([]));
    }

    #[test]
    fn a_restored_tab_goes_back_to_where_it_was_scrolled_once() {
        let db = TempDb::new("scroll");
        let fake = FakeEngine::new();
        let saved = |url: &str, scroll| SavedTab {
            url: url.into(),
            title: String::new(),
            persona: renegade_personas::FIRST.into(),
            scroll,
            ..SavedTab::default()
        };
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: vec![
                    saved("https://a.example/", (0, 500)),
                    saved("https://b.example/#part", (0, 300)),
                ],
                active: 0,
                ..Session::default()
            }],
            ..Start::default()
        };
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let say = |view: ViewId, url: &str, main: bool, message: &str| {
            let frame = Frame {
                main,
                url: url.into(),
                page: url.into(),
                ..Default::default()
            };
            let answer = browser.on_agent_message(view, &frame, message);
            answer.map_or(Value::Null, |a| serde_json::from_str(&a).unwrap())
        };
        let start = r#"{"t":"start"}"#;
        // Not to a frame, nor at another address (a redirect), nor in an answer to its names.
        assert_eq!(
            say(A, "https://a.example/", false, start)["scroll"],
            Value::Null
        );
        assert_eq!(
            say(A, "https://elsewhere.example/", true, start)["scroll"],
            Value::Null
        );
        assert_eq!(
            say(A, "https://a.example/", true, start)["scroll"],
            Value::Null
        );
        // Once, the first time its page starts where it was put away; never where the address
        // names a place of its own.
        let start_b = say(B, "https://b.example/#part", true, start);
        assert_eq!(start_b["scroll"], Value::Null);
        assert_eq!(start_b["generic"], true);
        let other = FakeEngine::new();
        let again = Browser::new(
            other.clone(),
            engines(),
            memory(),
            Start {
                session: vec![Session {
                    window: None,
                    tabs: vec![saved("https://a.example/", (0, 500))],
                    active: 0,
                    ..Session::default()
                }],
                ..Start::default()
            },
            no_lists(),
        );
        other.script([EngineEvent::Ready]);
        other.replay(&again);
        let frame = |main| Frame {
            main,
            url: "https://a.example/".into(),
            page: "https://a.example/".into(),
            ..Default::default()
        };
        let names = r#"{"t":"names","classes":["x"],"ids":[]}"#;
        assert_eq!(again.on_agent_message(A, &frame(true), names), None);
        let answer = again.on_agent_message(A, &frame(true), start).unwrap();
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["scroll"], json!([0, 500]));
        let answer = again.on_agent_message(A, &frame(true), start).unwrap();
        assert!(!answer.contains("scroll"));
        // Where the page is scrolled is kept with the session; a frame's scroll is not the page's.
        say(
            A,
            "https://a.example/",
            true,
            r#"{"t":"scroll","x":0,"y":1200}"#,
        );
        say(
            A,
            "https://a.example/",
            false,
            r#"{"t":"scroll","x":0,"y":7}"#,
        );
        browser.flush();
        let scrolls: Vec<(i32, i32)> = (db.store().session().unwrap()[0].tabs.iter())
            .map(|t| t.scroll)
            .collect();
        assert_eq!(scrolls, [(0, 1200), (0, 300)]);
        // A new address starts at the top.
        fake.script([EngineEvent::AddressChanged {
            view: B,
            url: "https://c.example/".into(),
        }]);
        fake.replay(&browser);
        // Closed, the page keeps its place on the shelf, and comes back to it.
        say(
            B,
            "https://c.example/",
            true,
            r#"{"t":"scroll","x":0,"y":900}"#,
        );
        fake.script([EngineEvent::ViewClosed {
            view: B,
            with_window: false,
        }]);
        fake.replay(&browser);
        browser.flush();
        assert_eq!(db.store().shelf().unwrap()[0].scroll, (0, 900));
        fake.take_calls();
        let state = rpc_json(&browser, "ready", json!({}));
        let id = state["shelf"][0]["id"].clone();
        rpc(&browser, "unshelve", json!({ "id": id }));
        let view = (fake.take_calls().into_iter())
            .find_map(|call| match call {
                Call::CreateView { view, .. } => Some(view),
                _ => None,
            })
            .expect("a tab made");
        let back = say(view, "https://c.example/", true, start);
        assert_eq!(back["scroll"], json!([0, 900]));
    }

    #[test]
    fn tabs_not_viewed_for_days_are_dimmed_then_shelved() {
        let day = DAY_MS;
        let saved = |url: &str, ago: i64, pinned: bool| SavedTab {
            url: url.into(),
            title: String::new(),
            persona: renegade_personas::FIRST.into(),
            pinned,
            last_viewed: now() - ago,
            ..SavedTab::default()
        };
        let fake = FakeEngine::new();
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: vec![
                    saved("https://pinned.example/", 30 * day, true),
                    saved("https://showing.example/", 30 * day, false),
                    saved("https://old.example/", 8 * day, false),
                    saved("https://aside.example/", 4 * day, false),
                    saved("https://fresh.example/", day / 2, false),
                    saved("renegade://newtab/", 30 * day, false),
                ],
                active: 1,
                ..Session::default()
            }],
            shelve_days: Some(7),
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // Dimmed after three days not viewed; never the tab showing.
        let state = rpc_json(&browser, "ready", json!({}));
        let stale: Vec<bool> = (state["tabs"].as_array().unwrap().iter())
            .map(|t| t["stale"] == true)
            .collect();
        assert_eq!(stale, [true, false, true, true, false, true]);
        // The hourly check: only the web page not viewed for a week goes, to the shelf.
        let views: Vec<u64> = (state["tabs"].as_array().unwrap().iter())
            .map(|t| t["id"].as_u64().unwrap())
            .collect();
        fake.take_calls();
        fake.script([EngineEvent::PageStarted {
            view: ViewId(views[1]),
        }]);
        fake.replay(&browser);
        let closed: Vec<Call> = (fake.take_calls().into_iter())
            .filter(|c| matches!(c, Call::CloseView(_)))
            .collect();
        assert_eq!(closed, [Call::CloseView(ViewId(views[2]))]);
        fake.script([EngineEvent::ViewClosed {
            view: ViewId(views[2]),
            with_window: false,
        }]);
        fake.replay(&browser);
        let shelf = rpc_json(&browser, "ready", json!({}))["shelf"].clone();
        assert_eq!(shelf[0]["url"], "https://old.example/");
        // Settings: only the days it offers.
        let ask = |body: Value| {
            let request = settings_request("setTabAgeing", body, "renegade://settings/", true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        assert!(ask(json!({ "staleDays": "2" }))["error"].is_string());
        assert_eq!(
            ask(json!({ "staleDays": "14", "shelveDays": "off" }))["ok"],
            true
        );
        // Two weeks now: the tab aside for four days is not dimmed any more.
        let state = rpc_json(&browser, "ready", json!({}));
        let tabs = state["tabs"].as_array().unwrap();
        let aside = tabs.iter().find(|t| t["url"] == "https://aside.example/");
        assert_eq!(aside.unwrap()["stale"], false);
    }

    #[test]
    fn a_trail_saved_and_closed_comes_back_as_a_session_lazily() {
        const C: ViewId = ViewId(4);
        let db = TempDb::new("sessions");
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/", "https://b.example/"]);
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        // A opens C: a trail of two.
        fake.script([EngineEvent::OpenRequested {
            opener: A,
            url: "https://c.example/".into(),
            background: true,
        }]);
        fake.replay(&browser);
        // Save and close, from any of its tabs: its tabs close, and none goes to the shelf.
        fake.take_calls();
        rpc(&browser, "saveTrail", json!({ "id": C.0 }));
        let closed: Vec<Call> = (fake.take_calls().into_iter())
            .filter(|c| matches!(c, Call::CloseView(_)))
            .collect();
        assert_eq!(closed, [Call::CloseView(A), Call::CloseView(C)]);
        for view in [A, C] {
            fake.script([EngineEvent::ViewClosed {
                view,
                with_window: false,
            }]);
            fake.replay(&browser);
        }
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["shelf"], json!([]));
        assert_eq!(
            state["sessions"],
            json!([{ "id": 1, "name": "a.example", "count": 2, "summary": "" }])
        );
        browser.flush();
        let kept = db.store().named_sessions().unwrap();
        assert_eq!(kept[0].tabs[1].parent, Some(0));
        // Find anything: the address bar finds it by a tab's address.
        let found = rpc_json(
            &browser,
            "suggest",
            json!({ "text": "c.exam", "anchor": {} }),
        );
        let session = json!({ "title": "a.example", "url": "2 tabs", "kind": "session" });
        assert!(found["rows"].as_array().unwrap().contains(&session));
        assert_eq!(shortcut(ctrl(VK_K)), Some(Command::FocusAddress));
        // Resume: the tabs at once, blank; the first shows and loads; the other waits.
        fake.take_calls();
        rpc(&browser, "resumeSession", json!({ "id": 1 }));
        let calls = fake.take_calls();
        let made: Vec<ViewId> = (calls.iter())
            .filter_map(|c| match c {
                Call::CreateView { view, opts } if opts.url == "about:blank" => Some(*view),
                _ => None,
            })
            .collect();
        assert_eq!(made.len(), 2);
        assert!(calls.contains(&Call::Navigate(made[0], "https://a.example/".into())));
        assert!(
            !calls
                .iter()
                .any(|c| matches!(c, Call::Navigate(v, _) if *v == made[1]))
        );
        // Its blank page is not its address; shown, it loads.
        fake.script([EngineEvent::AddressChanged {
            view: made[1],
            url: "about:blank".into(),
        }]);
        fake.replay(&browser);
        let tree = tree(&fake, &browser);
        assert_eq!(tree[2], (made[1].0, 1, made[0].0, false));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["tabs"][2]["url"], "https://c.example/");
        fake.take_calls();
        rpc(&browser, "select", json!({ "id": made[1].0 }));
        assert!(
            fake.take_calls()
                .contains(&Call::Navigate(made[1], "https://c.example/".into()))
        );
        // The session stays until deleted.
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["sessions"][0]["id"],
            1
        );
        rpc(&browser, "deleteSession", json!({ "id": 1 }));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["sessions"],
            json!([])
        );
        browser.flush();
        assert!(db.store().named_sessions().unwrap().is_empty());
    }

    #[test]
    fn a_tab_an_extension_opened_becomes_a_tab_of_its_persona() {
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/"]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let persona = rpc_json(&browser, "ready", json!({}))["tabs"][0]["persona"].clone();
        let url = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/options.html";
        fake.take_calls();
        fake.script([EngineEvent::ExtensionTab {
            persona: persona.as_str().unwrap().into(),
            url: url.into(),
        }]);
        fake.replay(&browser);
        let calls = fake.take_calls();
        let created = calls.iter().find_map(|c| match c {
            Call::CreateView { view, opts } => Some((*view, opts.clone())),
            _ => None,
        });
        let (_, opts) = created.expect("a tab for it");
        assert_eq!(opts.url, url);
        assert_eq!(opts.persona, persona.as_str().unwrap());
        let tabs = rpc_json(&browser, "ready", json!({}))["tabs"].clone();
        assert_eq!(tabs.as_array().unwrap().len(), 2);
        assert_eq!(tabs[1]["active"], true, "shown");
    }

    #[test]
    fn a_link_from_another_program_opens_as_a_tab_in_front() {
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/"]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        fake.script([EngineEvent::Relaunched {
            args: vec!["javascript:alert(1)".into(), "https://b.example/".into()],
            cwd: String::new(),
        }]);
        fake.replay(&browser);
        let calls = fake.take_calls();
        let created: Vec<_> = (calls.iter())
            .filter_map(|c| match c {
                Call::CreateView { opts, .. } => Some(opts.url.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            created,
            ["https://b.example/"],
            "the javascript: URL is refused"
        );
        assert!(calls.iter().any(|c| matches!(c, Call::ActivateWindow(_))));
        let tabs = rpc_json(&browser, "ready", json!({}))["tabs"].clone();
        assert_eq!(tabs[1]["active"], true, "shown");
    }

    #[test]
    fn a_shift_click_peeks_esc_closes_and_ctrl_enter_keeps() {
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/", "https://b.example/"]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let area = json!({ "x": 0, "y": 80, "width": 1200, "height": 800 });
        rpc(&browser, "layout", area);
        let peek = |url: &str| {
            fake.take_calls();
            fake.script([EngineEvent::PeekRequested {
                opener: A,
                url: url.into(),
            }]);
            fake.replay(&browser);
            let calls = fake.take_calls();
            let view = calls.iter().find_map(|c| match c {
                Call::CreateView { view, .. } => Some(*view),
                _ => None,
            });
            (view.expect("a view for the peek"), calls)
        };
        // Over the page, inset, showing, with the keyboard; no tab of its own yet.
        let (first, calls) = peek("https://c.example/");
        let inset = Rect {
            x: 100,
            y: 130,
            width: 1000,
            height: 700,
        };
        assert!(calls.contains(&Call::SetBounds(first, inset)));
        assert!(calls.contains(&Call::SetVisible(first, true)));
        assert!(calls.contains(&Call::Focus(first)));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["peek"]["url"], "https://c.example/");
        assert_eq!(state["tabs"].as_array().unwrap().len(), 2);
        // Esc in it closes it; the page under it gets the keyboard back.
        assert!(browser.on_key(first, plain(VK_ESCAPE)));
        let calls = fake.take_calls();
        assert!(calls.contains(&Call::CloseView(first)));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["peek"], Value::Null);
        // Esc elsewhere is the page's, as before.
        assert!(!browser.on_key(A, plain(VK_ESCAPE)));
        // Ctrl+Enter keeps it: a tab under its opener, showing, the whole page area.
        let (kept, _) = peek("https://d.example/");
        let keep = Key {
            code: VK_RETURN,
            ctrl: true,
            ..Key::default()
        };
        assert!(browser.on_key(kept, keep));
        let full = Rect {
            x: 0,
            y: 80,
            width: 1200,
            height: 800,
        };
        assert!(fake.take_calls().contains(&Call::SetBounds(kept, full)));
        let tree = tree(&fake, &browser);
        assert_eq!(tree[1], (kept.0, 1, A.0, false));
        // A peek goes when another tab is chosen.
        let (third, _) = peek("https://e.example/");
        rpc(&browser, "select", json!({ "id": B.0 }));
        assert!(fake.take_calls().contains(&Call::CloseView(third)));
    }

    #[test]
    fn split_view_shows_two_tabs_side_by_side() {
        const C: ViewId = ViewId(4);
        let fake = FakeEngine::new();
        let start = with_urls(&[
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
        ]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let area = json!({ "x": 0, "y": 80, "width": 1000, "height": 600 });
        rpc(&browser, "layout", area);
        let full = Rect {
            x: 0,
            y: 80,
            width: 1000,
            height: 600,
        };
        let left = Rect { width: 500, ..full };
        let right = Rect {
            x: 500,
            width: 500,
            ..full
        };
        // B was viewed, then A: split view puts A on the left, B (viewed last before) on the right.
        rpc(&browser, "select", json!({ "id": B.0 }));
        rpc(&browser, "select", json!({ "id": A.0 }));
        fake.take_calls();
        let command = |text: &str| {
            rpc(&browser, "suggest", json!({ "text": text, "anchor": {} }));
            rpc(&browser, "go", json!({ "text": text, "row": 0 }));
        };
        command("> split view with");
        let calls = commands(&fake);
        assert!(calls.contains(&Call::SetBounds(A, left)));
        assert!(calls.contains(&Call::SetBounds(B, right)));
        assert!(calls.contains(&Call::SetVisible(B, true)));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["split"],
            json!([A.0, B.0])
        );
        // A click into the right-hand page makes it the showing tab; nothing moves.
        fake.script([EngineEvent::FocusChanged(Some(B))]);
        fake.replay(&browser);
        let state = rpc_json(&browser, "ready", json!({}));
        let active = (state["tabs"].as_array().unwrap().iter()).find(|t| t["active"] == true);
        assert_eq!(active.unwrap()["id"], B.0);
        // Choosing a third tab: it takes the showing side, B's; A stays on the left.
        fake.take_calls();
        rpc(&browser, "select", json!({ "id": C.0 }));
        let calls = commands(&fake);
        assert!(calls.contains(&Call::SetBounds(C, right)));
        assert!(calls.contains(&Call::SetVisible(B, false)));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["split"],
            json!([A.0, C.0])
        );
        // Closing one side ends it: the other fills the page area.
        fake.take_calls();
        fake.script([EngineEvent::ViewClosed {
            view: C,
            with_window: false,
        }]);
        fake.replay(&browser);
        assert!(commands(&fake).contains(&Call::SetBounds(A, full)));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["split"], Value::Null);
        // Split again, then end it: the other side is hidden, the showing one full again.
        command("> split view with");
        fake.take_calls();
        command("> end split");
        let calls = commands(&fake);
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, Call::SetVisible(_, false)))
        );
        assert!(calls.contains(&Call::SetBounds(A, full)));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["split"], Value::Null);
    }

    #[test]
    fn a_link_to_a_page_already_open_offers_that_tab() {
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/", "https://b.example/page"]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let open = |url: &str| {
            fake.script([EngineEvent::OpenRequested {
                opener: A,
                url: url.into(),
                background: false,
            }]);
            fake.replay(&browser);
        };
        let made = |fake: &FakeEngine| {
            (fake.take_calls().into_iter())
                .filter(|c| matches!(c, Call::CreateView { .. }))
                .count()
        };
        fake.take_calls();
        // B's page (another fragment): no new tab; the shell offers B.
        open("https://b.example/page#part");
        assert_eq!(made(&fake), 0);
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["duplicate"]["url"], "https://b.example/page#part");
        // Switch: B shows, and the offer goes.
        rpc(&browser, "duplicate", json!({ "choice": "switch" }));
        assert!(fake.take_calls().contains(&Call::SetVisible(B, true)));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["duplicate"],
            Value::Null
        );
        // Open another after all: the tab the link asked for.
        open("https://b.example/page");
        rpc(&browser, "duplicate", json!({ "choice": "open" }));
        assert_eq!(made(&fake), 1);
        // Never mind: nothing; and a page not open yet opens as before.
        open("https://b.example/page");
        rpc(&browser, "duplicate", json!({ "choice": "dismiss" }));
        assert_eq!(made(&fake), 0);
        open("https://c.example/");
        assert_eq!(made(&fake), 1);
    }

    #[test]
    fn the_tabs_go_along_the_top_in_new_windows_or_by_the_windows_own_switch() {
        let db = TempDb::new("strip");
        let fake = FakeEngine::new();
        let writer = db.store().into_writer();
        let start = with_urls(&["https://a.example/"]);
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // Down the side by default.
        assert_eq!(rpc_json(&browser, "ready", json!({}))["strip"], false);
        let ask = |body: Value, frame: &str| {
            let request = settings_request("setStrip", body, frame, true);
            browser.on_page_request(request).status
        };
        // Only the settings page changes the default, and it is kept; an open window keeps its
        // own layout, a new one takes the default (D165).
        assert_eq!(ask(json!({ "on": true }), "renegade://test/"), 403);
        assert_eq!(ask(json!({ "on": true }), "renegade://settings/"), 200);
        assert_eq!(rpc_json(&browser, "ready", json!({}))["strip"], false);
        browser.flush();
        assert_eq!(db.store().get(TABS_STRIP).unwrap(), Some(true));
        rpc(&browser, "newWindow", json!({}));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["strip"], true);
        // The window's own switch changes that window only.
        rpc(&browser, "setWindowStrip", json!({ "on": false }));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["strip"], false);
    }

    #[test]
    fn the_theme_is_served_as_theme_css_and_changes_without_a_restart() {
        let db = TempDb::new("theme");
        let fake = FakeEngine::new();
        let writer = db.store().into_writer();
        let start = with_urls(&["renegade://settings/"]);
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // A second window, with a new tab (4) under its shell (3).
        assert!(browser.on_key(A, ctrl(VK_N)));
        let css = |host: &str| {
            let url = format!("renegade://{host}/theme.css");
            let request = PageRequest {
                url,
                method: "GET".into(),
                from_shell: host == "shell",
                ..Default::default()
            };
            let response = browser.on_page_request(request);
            assert_eq!((response.status, response.mime.as_str()), (200, "text/css"));
            String::from_utf8(response.body).unwrap()
        };
        let set = |theme: &str| {
            let request = settings_request(
                "setTheme",
                json!({ "theme": theme }),
                pages::SETTINGS_URL,
                true,
            );
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        // Dark by default: the tokens' own values, nothing to add.
        assert_eq!(css("settings"), "");
        assert_eq!(set("sepia")["error"], "theme must be dark, light or system");
        fake.take_calls();
        assert_eq!(set("light")["ok"], true);
        // Every page that imports it takes it again, in every window: the shells, the settings
        // tab and the second window's new tab.
        let mut reloaded: Vec<ViewId> = (fake.take_calls().into_iter())
            .filter_map(|c| match c {
                Call::RunScript(view, js) if js == pages::STYLE_RELOAD => Some(view),
                _ => None,
            })
            .collect();
        reloaded.sort();
        assert_eq!(reloaded, [SHELL, A, ViewId(3), ViewId(4)]);
        for host in ["shell", "settings", "newtab", "reforge"] {
            assert!(css(host).starts_with("/*") && css(host).contains("color-scheme: light"));
        }
        assert_eq!(set("system")["ok"], true);
        assert!(css("welcome").starts_with("@media (prefers-color-scheme: light) {"));
        let get = settings_request("get", json!({}), pages::SETTINGS_URL, true);
        let get: Value = serde_json::from_slice(&browser.on_page_request(get).body).unwrap();
        assert_eq!(get["theme"], "system");
        browser.flush();
        assert_eq!(db.store().get(THEME).unwrap().as_deref(), Some("system"));
    }

    #[test]
    fn the_user_stylesheet_is_served_to_renegade_pages_only_and_not_in_safe_mode() {
        let db = TempDb::new("user-css");
        let file = db.0.join("user.css");
        let run = |safe_mode: bool| {
            let fake = FakeEngine::new();
            let start = Start {
                user_css: file.clone(),
                safe_mode,
                ..with_urls(&["renegade://settings/"])
            };
            let browser = Browser::new(
                fake.clone(),
                engines(),
                db.store().into_writer(),
                start,
                no_lists(),
            );
            fake.script([EngineEvent::Ready]);
            fake.replay(&browser);
            (fake, browser)
        };
        let css = |browser: &Browser<FakeEngine>, frame_url: &str, from_shell: bool| {
            let response = browser.on_page_request(PageRequest {
                url: "renegade://newtab/user.css".into(),
                method: "GET".into(),
                from_shell,
                frame_url: frame_url.into(),
                ..Default::default()
            });
            (response.status, String::from_utf8(response.body).unwrap())
        };
        let rpc = |browser: &Browser<FakeEngine>, command: &str| {
            let request = settings_request(command, json!({}), pages::SETTINGS_URL, true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        let (fake, browser) = run(false);
        // No file: nothing, not an error.
        assert_eq!(
            css(&browser, "renegade://newtab/", false),
            (200, String::new())
        );
        // Show file makes it, with a comment that says what it is for, and never overwrites it.
        assert_eq!(rpc(&browser, "showUserCss")["ok"], true);
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("/*"));
        std::fs::write(&file, "body { color: red }").unwrap();
        assert_eq!(rpc(&browser, "showUserCss")["ok"], true);
        // Read at each request: an edit shows without a restart.
        let edited = (200, "body { color: red }".to_owned());
        assert_eq!(css(&browser, "renegade://newtab/", false), edited);
        assert_eq!(css(&browser, "", true), edited);
        // A web page's frame gets nothing (the engine already keeps it from the scheme).
        assert_eq!(css(&browser, "https://evil.test/", false).0, 403);
        // Apply takes it again in the shell and the settings tab.
        fake.take_calls();
        assert_eq!(rpc(&browser, "applyUserCss")["ok"], true);
        let reloaded = (fake.take_calls().into_iter())
            .filter(|c| matches!(c, Call::RunScript(_, js) if js == pages::STYLE_RELOAD))
            .count();
        assert_eq!(reloaded, 2);
        assert_eq!(rpc(&browser, "get")["safeMode"], false);
        drop(browser);
        // A safe-mode start ignores the file, and Settings says so.
        let (_fake, browser) = run(true);
        assert_eq!(
            css(&browser, "renegade://newtab/", false),
            (200, String::new())
        );
        assert_eq!(rpc(&browser, "get")["safeMode"], true);
    }

    fn gesture(
        fake: &FakeEngine,
        browser: &Browser<FakeEngine>,
        view: ViewId,
        gesture: Gesture,
    ) -> Vec<Call> {
        fake.script([EngineEvent::Gesture { view, gesture }]);
        fake.replay(browser);
        fake.take_calls()
    }

    fn stroke(moves: &str) -> Gesture {
        Gesture::Stroke {
            moves: moves.into(),
            at: (10, 20),
        }
    }

    #[test]
    fn mouse_gestures_run_their_commands() {
        let (fake, browser) = started();
        let made = |g| gesture(&fake, &browser, A, g);
        assert_eq!(made(stroke("L")), [Call::Nav(A, Nav::Back), Call::Focus(A)]);
        assert!(made(stroke("UD")).contains(&Call::Nav(A, Nav::Reload)));
        assert!(made(stroke("UL")).contains(&Call::Nav(A, Nav::Stop)));
        assert!(made(Gesture::RockerForward).contains(&Call::Nav(A, Nav::Forward)));
        // A stroke no gesture has does nothing.
        assert!(made(stroke("LRL")).is_empty());
        // Down: a new tab; down then up: the tab again, after it.
        assert!(
            matches!(&made(stroke("D"))[0], Call::CreateView { opts, .. } if opts.url == "renegade://newtab/")
        );
        assert!(
            matches!(&made(stroke("DU"))[0], Call::CreateView { opts, .. } if opts.url == "renegade://newtab/")
        );
        // Up asks the page what is where the stroke began: a link opens behind.
        let ask_page = |answer: Value| {
            let calls = made(stroke("U"));
            let [
                Call::DevTools {
                    id, method, params, ..
                },
            ] = &calls[..]
            else {
                panic!("{calls:?}");
            };
            assert_eq!(method, "Runtime.evaluate");
            assert!(params.contains("elementFromPoint(10, 20)"));
            let result = Ok(json!({ "result": { "value": answer } }).to_string());
            fake.script([EngineEvent::DevTools { id: *id, result }]);
            fake.replay(&browser);
            fake.take_calls()
        };
        let calls = ask_page(json!("https://c.example/"));
        let Some(Call::CreateView { view, opts }) = calls.first() else {
            panic!("{calls:?}");
        };
        assert_eq!(opts.url, "https://c.example/");
        assert!(!calls.contains(&Call::Focus(*view)), "in the background");
        assert!(ask_page(json!("javascript:alert(1)")).is_empty());
        assert!(
            ask_page(Value::Null).is_empty(),
            "no link: the page scrolled itself"
        );
    }

    #[test]
    fn a_gesture_is_drawn_changed_and_removed_in_settings() {
        let db = TempDb::new("gestures");
        let fake = FakeEngine::new();
        let writer = db.store().into_writer();
        let start = with_urls(&["renegade://settings/"]);
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let told = |fake: &FakeEngine| {
            (fake.take_calls().into_iter())
                .filter_map(|c| match c {
                    Call::SetGestures(setup) => Some(setup),
                    _ => None,
                })
                .next_back()
        };
        let setup = told(&fake).expect("told at start");
        assert!(setup.on && setup.trail && !setup.rocker);
        assert!(setup.names.contains(&("L".into(), "Back".into())));
        let ask = |command: &str, body: Value| -> Value {
            let request = settings_request(command, body, "renegade://settings/", true);
            serde_json::from_slice(&browser.on_page_request(request).body).unwrap()
        };
        assert_eq!(ask("gestures", json!({}))["map"]["DR"], "closeTab");
        assert_eq!(
            ask("recordGesture", json!({ "action": "nothing" }))["recording"],
            Value::Null
        );
        assert_eq!(
            ask("recordGesture", json!({ "action": "find" }))["recording"],
            "find"
        );
        // The stroke drawn now is the new gesture, and runs nothing.
        assert!(
            !gesture(&fake, &browser, A, stroke("RDLU"))
                .iter()
                .any(|c| matches!(c, Call::PageCommand(..)))
        );
        let list = ask("gestures", json!({}));
        assert_eq!(list["map"]["RDLU"], "find");
        assert_eq!(list["recording"], Value::Null);
        let calls = gesture(&fake, &browser, A, stroke("RDLU"));
        assert!(calls.contains(&Call::PageCommand(A, PageCommand::Find)));
        // Removed, and the rockers on: kept, and the engine told.
        let mut changed = list;
        changed["map"].as_object_mut().unwrap().remove("RDLU");
        changed["rocker"] = true.into();
        ask("setGestures", changed);
        assert!(told(&fake).expect("told again").rocker);
        browser.flush();
        let kept = db.store().get(GESTURES).unwrap().unwrap_or_default();
        let read = Gestures::from_text(&kept, mouse::known);
        assert!(read.rocker && !read.map.contains_key("RDLU") && read.map.contains_key("L"));
        // Reset: the list left out is Vivaldi's again.
        let reset = ask("setGestures", json!({ "rocker": true }));
        assert_eq!(reset["map"]["DU"], "duplicate");
    }

    #[test]
    fn a_shortcut_rebound_in_settings_takes_its_new_key_and_frees_its_old_ones() {
        let db = TempDb::new("shortcuts");
        let fake = FakeEngine::new();
        let writer = db.store().into_writer();
        let start = with_urls(&["renegade://settings/"]);
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let ask = |command: &str, body: Value| -> Value {
            let request = settings_request(command, body, "renegade://settings/", true);
            serde_json::from_slice(&browser.on_page_request(request).body).unwrap()
        };
        let row = |list: &Value| list.as_array().unwrap()[2].clone();
        assert_eq!(row(&ask("shortcuts", json!({})))["keys"], json!(["Ctrl+T"]));
        ask("recordShortcut", json!({ "name": "newTab" }));
        // A typing key is not one; Ctrl+M is, and the page hears it too.
        assert!(!browser.on_key(
            A,
            Key {
                code: 0x41,
                ..Key::default()
            }
        ));
        assert!(!browser.on_key(A, ctrl(0x4D)));
        let list = ask("shortcuts", json!({}));
        assert_eq!(row(&list)["keys"], json!(["Ctrl+M"]));
        assert_eq!(row(&list)["rebound"], true);
        fake.take_calls();
        assert!(!browser.on_key(A, ctrl(VK_T)), "Ctrl+T is the page's now");
        assert!(browser.on_key(A, ctrl(0x4D)));
        assert!(matches!(&fake.take_calls()[0], Call::CreateView { .. }));
        browser.flush();
        let kept = db.store().get(SHORTCUTS).unwrap().unwrap_or_default();
        assert_eq!(
            keys::Bindings::from_text(&kept).name_of(ctrl(0x4D)),
            Some("newTab")
        );
        // Back to its own key.
        ask("resetShortcut", json!({ "name": "newTab" }));
        assert!(!browser.on_key(A, ctrl(0x4D)));
        assert!(browser.on_key(A, ctrl(VK_T)));
    }

    #[test]
    fn ctrl_shift_b_hides_the_sidebar_and_it_stays_hidden() {
        let db = TempDb::new("sidebar");
        let fake = FakeEngine::new();
        let writer = db.store().into_writer();
        let start = with_urls(&["https://a.example/"]);
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["sidebarHidden"],
            false
        );
        let key = Key {
            shift: true,
            ..ctrl(VK_B)
        };
        assert!(browser.on_key(A, key));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["sidebarHidden"],
            true
        );
        browser.flush();
        assert_eq!(db.store().get(SIDEBAR_HIDDEN).unwrap(), Some(true));
        assert!(browser.on_key(A, key));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["sidebarHidden"],
            false
        );
    }

    #[test]
    fn links_open_as_children_in_their_trail_and_the_tree_is_kept() {
        let db = TempDb::new("tree");
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/", "https://b.example/"]);
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let open = |opener: ViewId, url: &str| EngineEvent::OpenRequested {
            opener,
            url: url.into(),
            background: true,
        };
        // A (2) opens C (4) and D (5); C opens E (6): each after the rest of its opener's trail.
        fake.script([open(A, "https://c.example/"), open(A, "https://d.example/")]);
        fake.replay(&browser);
        fake.script([open(ViewId(4), "https://e.example/")]);
        fake.replay(&browser);
        assert_eq!(
            tree(&fake, &browser),
            [
                (2, 0, 2, false),
                (4, 1, 2, false),
                (6, 2, 2, false),
                (5, 1, 2, false),
                (3, 0, 3, false),
            ]
        );
        // The trail is named after the place it started at, and can be renamed.
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(
            state["trails"],
            json!([{ "root": 2, "name": "a.example", "size": 4 }])
        );
        rpc(
            &browser,
            "renameTrail",
            json!({ "id": 6, "name": " trip " }),
        );
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["trails"][0]["name"], "trip");
        // It all comes back after a restart, the showing tab too.
        browser.flush();
        let saved = db.store().session().unwrap().remove(0);
        let parents: Vec<Option<usize>> = saved.tabs.iter().map(|t| t.parent).collect();
        assert_eq!(parents, [None, Some(0), Some(1), Some(0), None]);
        assert_eq!(saved.tabs[0].trail.as_deref(), Some("trip"));
        let again = FakeEngine::new();
        let start = Start {
            session: vec![saved],
            ..Start::default()
        };
        let restored = Browser::new(again.clone(), engines(), memory(), start, no_lists());
        again.script([EngineEvent::Ready]);
        again.replay(&restored);
        let shape = |tree: Vec<(u64, u64, u64, bool)>| -> Vec<u64> {
            tree.into_iter().map(|(_, depth, _, _)| depth).collect()
        };
        assert_eq!(shape(tree(&again, &restored)), [0, 1, 2, 1, 0]);
        // Closing C: E moves up to A. Closing A, the root: its first child starts the trail and
        // keeps its name.
        fake.script([EngineEvent::ViewClosed {
            view: ViewId(4),
            with_window: false,
        }]);
        fake.replay(&browser);
        assert_eq!(
            tree(&fake, &browser),
            [
                (2, 0, 2, false),
                (6, 1, 2, false),
                (5, 1, 2, false),
                (3, 0, 3, false)
            ]
        );
        fake.script([EngineEvent::ViewClosed {
            view: A,
            with_window: false,
        }]);
        fake.replay(&browser);
        assert_eq!(
            tree(&fake, &browser),
            [(6, 0, 6, false), (5, 0, 5, false), (3, 0, 3, false)]
        );
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["trails"], json!([]));
        // Pinned: first, out of any trail; a link from it starts a trail of its own.
        rpc(&browser, "pin", json!({ "id": 3, "pinned": true }));
        assert_eq!(tree(&fake, &browser)[0], (3, 0, 3, true));
        fake.script([open(B, "https://f.example/")]);
        fake.replay(&browser);
        assert_eq!(tree(&fake, &browser).last(), Some(&(7, 0, 7, false)));
        rpc(&browser, "pin", json!({ "id": 3, "pinned": false }));
        assert_eq!(tree(&fake, &browser)[0], (3, 0, 3, false));
    }

    #[test]
    fn tabs_are_dragged_and_stepped_through_the_tree_and_the_order_is_kept() {
        let db = TempDb::new("drag");
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/", "https://b.example/"]);
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let open = |url: &str| EngineEvent::OpenRequested {
            opener: A,
            url: url.into(),
            background: true,
        };
        // A (2) opens C (4) and D (5); then B (3).
        fake.script([open("https://c.example/"), open("https://d.example/")]);
        fake.replay(&browser);
        let ids = |fake: &FakeEngine| -> Vec<(u64, u64, bool)> {
            (tree(fake, &browser).into_iter())
                .map(|(id, depth, _, pinned)| (id, depth, pinned))
                .collect()
        };
        let mv = |body: Value| rpc_json(&browser, "moveTab", body);
        // Reordered within the trail, by a drag and by a step.
        mv(json!({ "id": 5, "to": 4, "place": "before" }));
        assert_eq!(
            ids(&fake),
            [(2, 0, false), (5, 1, false), (4, 1, false), (3, 0, false)]
        );
        rpc(&browser, "stepTab", json!({ "id": 4, "step": "up" }));
        assert_eq!(
            ids(&fake),
            [(2, 0, false), (4, 1, false), (5, 1, false), (3, 0, false)]
        );
        // B into A's trail, after its other children; a step under D; a step out again.
        mv(json!({ "id": 3, "to": 2, "place": "into" }));
        assert_eq!(
            ids(&fake),
            [(2, 0, false), (4, 1, false), (5, 1, false), (3, 1, false)]
        );
        rpc(&browser, "stepTab", json!({ "id": 3, "step": "in" }));
        assert_eq!(ids(&fake)[3], (3, 2, false));
        rpc(&browser, "stepTab", json!({ "id": 3, "step": "out" }));
        assert_eq!(ids(&fake)[3], (3, 1, false));
        // Nothing goes under itself; at an end a step does nothing.
        assert!(mv(json!({ "id": 2, "to": 4, "place": "into" }))["error"].is_string());
        rpc(&browser, "stepTab", json!({ "id": 3, "step": "down" }));
        assert_eq!(ids(&fake)[3], (3, 1, false));
        // C to the root level, a trail of its own, at the end.
        mv(json!({ "id": 4, "end": "tabs" }));
        assert_eq!(
            ids(&fake),
            [(2, 0, false), (5, 1, false), (3, 1, false), (4, 0, false)]
        );
        // A onto the pinned row: pinned alone, its children move up.
        mv(json!({ "id": 2, "end": "pinned" }));
        assert_eq!(
            ids(&fake),
            [(2, 0, true), (5, 0, false), (3, 0, false), (4, 0, false)]
        );
        // C dropped before A in the pinned row: pinned first; dropped after B: unpinned there.
        mv(json!({ "id": 4, "to": 2, "place": "before" }));
        assert_eq!(ids(&fake)[..2], [(4, 0, true), (2, 0, true)]);
        mv(json!({ "id": 4, "to": 3, "place": "after" }));
        assert_eq!(
            ids(&fake),
            [(2, 0, true), (5, 0, false), (3, 0, false), (4, 0, false)]
        );
        // The keys move the showing tab (D, after a click): Ctrl+Shift+PgDn, Alt+Shift+Right.
        rpc(&browser, "select", json!({ "id": 5 }));
        let ctrl_shift_next = Key {
            shift: true,
            ..ctrl(VK_NEXT)
        };
        assert!(browser.on_key(SHELL, ctrl_shift_next));
        assert_eq!(
            ids(&fake)[1..],
            [(3, 0, false), (5, 0, false), (4, 0, false)]
        );
        let alt_shift_right = Key {
            code: VK_RIGHT,
            shift: true,
            alt: true,
            ..Key::default()
        };
        assert!(browser.on_key(SHELL, alt_shift_right));
        assert_eq!(
            ids(&fake)[1..],
            [(3, 0, false), (5, 1, false), (4, 0, false)]
        );
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["tabs"][2]["parent"], 3);
        assert_eq!(state["tabs"][2]["active"], true);
        // The order and the tree come back after a restart.
        browser.flush();
        let saved = db.store().session().unwrap().remove(0);
        let shape: Vec<(Option<usize>, bool)> =
            saved.tabs.iter().map(|t| (t.parent, t.pinned)).collect();
        assert_eq!(
            shape,
            [(None, true), (None, false), (Some(1), false), (None, false)]
        );
        assert_eq!(saved.tabs[2].url, "https://d.example/");
    }

    #[test]
    fn tabs_are_grouped_moved_in_and_out_ungrouped_and_groups_come_back_without_burners() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("groups");
        let fake = FakeEngine::new();
        let start = Start {
            urls: ["a", "b", "c", "d"]
                .map(|u| format!("https://{u}.example/"))
                .into(),
            personas: vec![first],
            identity: Some(identity),
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let state = |browser: &Browser<FakeEngine>| rpc_json(browser, "ready", json!({}));
        // (id, group) in the tabs' order.
        let shape = |browser: &Browser<FakeEngine>| -> Vec<(u64, Option<u64>)> {
            (state(browser)["tabs"].as_array().unwrap().iter())
                .map(|t| (t["id"].as_u64().unwrap(), t["group"].as_u64()))
                .collect()
        };
        // B (3) and D (5) grouped: together, where B was.
        rpc(&browser, "groupTabs", json!({ "ids": [3, 5] }));
        let g = state(&browser)["groups"][0]["id"].as_u64().unwrap();
        assert_eq!(
            shape(&browser),
            [(2, None), (3, Some(g)), (5, Some(g)), (4, None)]
        );
        // Renamed and coloured; a colour not offered is ignored.
        rpc(
            &browser,
            "editGroup",
            json!({ "group": g, "name": " work ", "colour": "red" }),
        );
        rpc(
            &browser,
            "editGroup",
            json!({ "group": g, "colour": "magenta" }),
        );
        assert_eq!(
            state(&browser)["groups"],
            json!([{ "id": g, "name": "work", "colour": "red", "size": 2, "folded": false }])
        );
        // A tab opened from D joins the group; C dropped before B joins it, dropped at the end
        // leaves it.
        fake.script([EngineEvent::OpenRequested {
            opener: ViewId(5),
            url: "https://e.example/".into(),
            background: true,
        }]);
        fake.replay(&browser);
        assert_eq!(shape(&browser)[3], (6, Some(g)));
        rpc(
            &browser,
            "moveTab",
            json!({ "id": 4, "to": 3, "place": "before" }),
        );
        assert_eq!(shape(&browser)[1], (4, Some(g)));
        rpc(&browser, "moveTab", json!({ "id": 4, "end": "tabs" }));
        assert_eq!(
            shape(&browser),
            [
                (2, None),
                (3, Some(g)),
                (5, Some(g)),
                (6, Some(g)),
                (4, None)
            ]
        );
        // A grouped tab pinned leaves its group.
        rpc(&browser, "pin", json!({ "id": 6, "pinned": true }));
        assert_eq!(
            shape(&browser),
            [(6, None), (2, None), (3, Some(g)), (5, Some(g)), (4, None)]
        );
        // A burner's tab grouped with C: the group is saved without it.
        assert!(browser.on_key(
            A,
            Key {
                shift: true,
                ..ctrl(VK_N)
            }
        ));
        let burner = shape(&browser).last().unwrap().0;
        rpc(&browser, "groupTabs", json!({ "ids": [4, burner] }));
        let h = state(&browser)["groups"][1]["id"].as_u64().unwrap();
        assert_eq!(shape(&browser)[4..], [(4, Some(h)), (burner, Some(h))]);
        // The first group folded (D164): it comes back folded.
        rpc(&browser, "editGroup", json!({ "group": g, "folded": true }));
        browser.flush();
        let saved = db.store().session().unwrap().remove(0);
        let groups: Vec<(String, Option<String>)> = (saved.tabs.iter())
            .map(|t| (t.url.clone(), t.group.as_ref().map(|g| g.name.clone())))
            .collect();
        let named =
            |u: &str, g: Option<&str>| (format!("https://{u}.example/"), g.map(String::from));
        assert_eq!(
            groups,
            [
                named("e", None),
                named("a", None),
                named("b", Some("work")),
                named("d", Some("work")),
                named("c", Some("c.example")),
            ]
        );
        // After a restart the groups come back, with their names and colours.
        let restarted = Browser::new(
            fake.clone(),
            engines(),
            memory(),
            Start {
                session: vec![saved],
                ..Start::default()
            },
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&restarted);
        let groups = state(&restarted)["groups"].clone();
        assert_eq!(groups[0]["name"], "work");
        assert_eq!(groups[0]["colour"], "red");
        assert_eq!(groups[0]["size"], 2);
        assert_eq!(groups[1]["size"], 1);
        assert_eq!(groups[0]["folded"], true);
        assert_eq!(groups[1]["folded"], false);
        // Ungrouped: the tabs stay where they are.
        let order: Vec<u64> = shape(&restarted).iter().map(|t| t.0).collect();
        rpc(&restarted, "ungroup", json!({ "group": groups[0]["id"] }));
        assert_eq!(state(&restarted)["groups"].as_array().unwrap().len(), 1);
        let after: Vec<u64> = shape(&restarted).iter().map(|t| t.0).collect();
        assert_eq!(after, order);
    }

    #[test]
    fn a_window_a_group_and_a_selection_are_saved_as_sessions_with_their_groups() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let db = TempDb::new("saved-groups");
        let fake = FakeEngine::new();
        let start = Start {
            urls: ["a", "b", "c", "d"]
                .map(|u| format!("https://{u}.example/"))
                .into(),
            personas: vec![first],
            identity: Some(identity),
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let state = |browser: &Browser<FakeEngine>| rpc_json(browser, "ready", json!({}));
        let closed = |fake: &FakeEngine| -> Vec<Call> {
            (fake.take_calls().into_iter())
                .filter(|c| matches!(c, Call::CloseView(_)))
                .collect()
        };
        // B (3) and D (5) a group, "work"; a burner tab at the end.
        rpc(&browser, "groupTabs", json!({ "ids": [3, 5] }));
        let g = state(&browser)["groups"][0]["id"].as_u64().unwrap();
        rpc(
            &browser,
            "editGroup",
            json!({ "group": g, "name": "work", "colour": "red" }),
        );
        assert!(browser.on_key(
            A,
            Key {
                shift: true,
                ..ctrl(VK_N)
            }
        ));
        let burner = (state(&browser)["tabs"].as_array().unwrap().last().unwrap())["id"]
            .as_u64()
            .unwrap();
        // The window: every tab but the burner's, and they stay open.
        fake.take_calls();
        rpc(&browser, "saveWindow", json!({}));
        assert_eq!(closed(&fake), []);
        // The group: named after it, its tabs closed.
        rpc(&browser, "saveTabs", json!({ "ids": [3, 5], "group": g }));
        assert_eq!(
            closed(&fake),
            [Call::CloseView(ViewId(3)), Call::CloseView(ViewId(5))]
        );
        for view in [3, 5] {
            fake.script([EngineEvent::ViewClosed {
                view: ViewId(view),
                with_window: false,
            }]);
            fake.replay(&browser);
        }
        // A selection with the burner's tab: the burner's stays open and unsaved.
        rpc(&browser, "saveTabs", json!({ "ids": [4, burner] }));
        assert_eq!(closed(&fake), [Call::CloseView(ViewId(4))]);
        // Only burners: nothing saved.
        rpc(&browser, "saveTabs", json!({ "ids": [burner] }));
        assert_eq!(closed(&fake), []);
        // Newest first.
        let names: Vec<Value> = (state(&browser)["sessions"].as_array().unwrap().iter())
            .map(|s| json!([s["name"], s["count"]]))
            .collect();
        assert_eq!(
            names,
            [
                json!(["c.example", 1]),
                json!(["work", 2]),
                json!(["All tabs · 4", 4])
            ]
        );
        browser.flush();
        let kept = db.store().named_sessions().unwrap();
        let groups = |i: usize| -> Vec<(String, Option<String>)> {
            (kept[i].tabs.iter())
                .map(|t| (t.url.clone(), t.group.as_ref().map(|g| g.name.clone())))
                .collect()
        };
        let named =
            |u: &str, g: Option<&str>| (format!("https://{u}.example/"), g.map(String::from));
        assert_eq!(
            groups(0),
            [
                named("a", None),
                named("b", Some("work")),
                named("d", Some("work")),
                named("c", None),
            ]
        );
        assert_eq!(
            groups(1),
            [named("b", Some("work")), named("d", Some("work"))]
        );
        // Resumed, the group comes back as a new group of its own, with its name and colour.
        rpc(&browser, "resumeSession", json!({ "id": 2 }));
        let after = state(&browser);
        let back = &after["groups"][0];
        assert_eq!(
            (
                back["name"].clone(),
                back["colour"].clone(),
                back["size"].clone()
            ),
            (json!("work"), json!("red"), json!(2))
        );
        assert_ne!(back["id"].as_u64(), Some(g));
    }

    #[test]
    fn the_welcome_page_shows_once_and_is_never_saved() {
        let db = TempDb::new("welcome");
        let fake = FakeEngine::new();
        let start = Start {
            show_welcome: true,
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        assert!(
            matches!(&commands(&fake)[1], Call::CreateView { opts, .. } if opts.url == pages::WELCOME_URL)
        );
        browser.flush();
        let store = db.store();
        assert_eq!(store.get(WELCOME_SHOWN).unwrap(), Some(true));
        assert!(store.session().unwrap().iter().all(|s| s.tabs.is_empty()));
    }

    /// A shell's request, from window `window`.
    fn rpc_in(browser: &Browser<FakeEngine>, window: ViewId, command: &str, body: Value) -> Value {
        let response = browser.on_page_request(PageRequest {
            url: format!("renegade://shell/rpc/{command}"),
            method: "POST".into(),
            body: body.to_string().into_bytes(),
            from_shell: true,
            window,
            ..PageRequest::default()
        });
        serde_json::from_slice(&response.body).unwrap()
    }

    /// The tabs a window's shell lists, by view.
    fn tab_ids(state: &Value) -> Vec<u64> {
        let tabs = state["tabs"].as_array().unwrap();
        tabs.iter().map(|t| t["id"].as_u64().unwrap()).collect()
    }

    #[test]
    fn ctrl_n_opens_a_window_of_its_own_and_tabs_move_between_windows_as_they_are() {
        let (fake, browser) = started();
        let second = ViewId(4);
        assert!(browser.on_key(A, ctrl(VK_N)));
        let calls = fake.take_calls();
        let opened = Call::OpenWindow {
            shell_url: pages::SHELL_URL.into(),
            bounds: None,
            view: second,
        };
        assert!(calls.contains(&opened));
        let new_tab = |c: &Call| {
            matches!(c, Call::CreateView { view: ViewId(5), opts }
            if opts.window == second && opts.url == pages::NEW_TAB_URL)
        };
        assert!(calls.iter().any(new_tab), "{calls:?}");
        // Each window's shell lists its own tabs, and the other windows by their showing tab.
        let first = rpc_in(&browser, SHELL, "ready", json!({}));
        assert_eq!(tab_ids(&first), [2, 3]);
        assert_eq!(tab_ids(&rpc_in(&browser, second, "ready", json!({}))), [5]);
        let windows = json!([{ "id": 4, "title": "", "url": pages::NEW_TAB_URL }]);
        assert_eq!(first["windows"], windows);
        // B moves to the second window: the same view, never loaded again, showing there in
        // front.
        fake.take_calls();
        rpc_in(
            &browser,
            SHELL,
            "moveToWindow",
            json!({ "id": 3, "window": 4 }),
        );
        let calls = commands(&fake);
        assert!(calls.contains(&Call::MoveView(B, second)), "{calls:?}");
        assert!(calls.contains(&Call::ActivateWindow(second)));
        let reloads = |c: &Call| match c {
            Call::Navigate(v, _) | Call::Nav(v, _) | Call::CloseView(v) => *v == B,
            _ => false,
        };
        assert!(!calls.iter().any(reloads), "{calls:?}");
        assert_eq!(tab_ids(&rpc_in(&browser, SHELL, "ready", json!({}))), [2]);
        let state = rpc_in(&browser, second, "ready", json!({}));
        assert_eq!(tab_ids(&state), [5, 3]);
        assert_eq!(state["tabs"][1]["active"], true);
        // What happens in a tab reaches it in its window, whichever window the user is in.
        fake.script([EngineEvent::TitleChanged {
            view: B,
            title: "Bee".into(),
        }]);
        fake.replay(&browser);
        let state = rpc_in(&browser, second, "ready", json!({}));
        assert_eq!(state["tabs"][1]["title"], "Bee");
        // A, the first window's last tab, goes to a new window; the engine closes the empty one.
        rpc_in(&browser, SHELL, "moveToWindow", json!({ "id": 2 }));
        let third = ViewId(6);
        assert!(commands(&fake).contains(&Call::MoveView(A, third)));
        fake.script([EngineEvent::WindowClosed(SHELL)]);
        fake.replay(&browser);
        let state = rpc_in(&browser, third, "ready", json!({}));
        assert_eq!(tab_ids(&state), [2]);
        let windows = json!([{ "id": 4, "title": "Bee", "url": "b" }]);
        assert_eq!(state["windows"], windows);
        // A new tab opens in the window the user is in, the one A went to.
        assert!(browser.on_key(A, ctrl(VK_T)));
        assert_eq!(
            tab_ids(&rpc_in(&browser, third, "ready", json!({}))),
            [2, 7]
        );
    }

    #[test]
    fn a_tab_dropped_outside_goes_to_the_window_there_or_a_new_one_at_the_point() {
        let fake = FakeEngine::new();
        let start = with_urls(&[
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
        ]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        let place = |x: i32, y: i32| WindowBounds {
            x,
            y,
            width: 1200,
            height: 800,
            maximized: false,
            screen: None,
        };
        fake.script([
            EngineEvent::Ready,
            EngineEvent::WindowChanged {
                window: SHELL,
                bounds: place(10, 40),
            },
        ]);
        fake.replay(&browser);
        fake.take_calls();
        // Over no window of ours: B (3) goes to a new window, its corner a little up and left of
        // the point, the first window's size; the same view, not loaded again.
        fake.set_window_at(None);
        rpc_in(
            &browser,
            SHELL,
            "dropOutside",
            json!({ "id": 3, "x": 900, "y": 500 }),
        );
        let second = ViewId(5);
        let calls = commands(&fake);
        let opened = Call::OpenWindow {
            shell_url: pages::SHELL_URL.into(),
            bounds: Some(place(852, 452)),
            view: second,
        };
        assert!(calls.contains(&opened), "{calls:?}");
        assert!(calls.contains(&Call::MoveView(B, second)));
        assert_eq!(tab_ids(&rpc_in(&browser, second, "ready", json!({}))), [3]);
        // Over its own window (its edge): nothing moves.
        fake.set_window_at(Some(SHELL));
        rpc_in(
            &browser,
            SHELL,
            "dropOutside",
            json!({ "id": 2, "x": 12, "y": 41 }),
        );
        let moved = |c: &Call| matches!(c, Call::MoveView(..) | Call::OpenWindow { .. });
        assert!(!commands(&fake).iter().any(moved));
        // Over the second window: C (4) moves there, and that window comes to the front.
        fake.set_window_at(Some(second));
        rpc_in(
            &browser,
            SHELL,
            "dropOutside",
            json!({ "id": 4, "x": 900, "y": 500 }),
        );
        let calls = commands(&fake);
        assert!(
            calls.contains(&Call::MoveView(ViewId(4), second)),
            "{calls:?}"
        );
        assert!(calls.contains(&Call::ActivateWindow(second)));
        assert_eq!(tab_ids(&rpc_in(&browser, SHELL, "ready", json!({}))), [2]);
        assert_eq!(
            tab_ids(&rpc_in(&browser, second, "ready", json!({}))),
            [3, 4]
        );
    }

    #[test]
    fn a_moved_tab_leaves_its_group_and_save_window_saves_only_its_own_window() {
        let fake = FakeEngine::new();
        let start = with_urls(&[
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
        ]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // B (3) and C (4) a group in the first window; a second window (5) with a new tab (6).
        rpc_in(&browser, SHELL, "groupTabs", json!({ "ids": [3, 4] }));
        let second = ViewId(5);
        assert!(browser.on_key(A, ctrl(VK_N)));
        let groups = |window: ViewId| {
            let state = rpc_in(&browser, window, "ready", json!({}));
            let tabs = state["tabs"].as_array().unwrap().clone();
            let tabs: Vec<(u64, Option<u64>)> = (tabs.iter())
                .map(|t| (t["id"].as_u64().unwrap(), t["group"].as_u64()))
                .collect();
            let sizes: Vec<u64> = (state["groups"].as_array().unwrap().iter())
                .map(|g| g["size"].as_u64().unwrap())
                .collect();
            (tabs, sizes)
        };
        let (tabs, sizes) = groups(SHELL);
        let g = tabs[1].1.expect("B grouped");
        assert_eq!((tabs[2].1, sizes), (Some(g), vec![2]));
        // C goes to the second window, out of its group: one tab left in it here, none there.
        rpc_in(
            &browser,
            SHELL,
            "moveToWindow",
            json!({ "id": 4, "window": 5 }),
        );
        assert_eq!(groups(SHELL), (vec![(2, None), (3, Some(g))], vec![1]));
        assert_eq!(groups(second), (vec![(6, None), (4, None)], vec![]));
        // B follows: the group, with no tab left, is gone from the first window too.
        rpc_in(
            &browser,
            SHELL,
            "moveToWindow",
            json!({ "id": 3, "window": 5 }),
        );
        assert_eq!(groups(SHELL), (vec![(2, None)], vec![]));
        assert_eq!(groups(second).1, Vec::<u64>::new());
        // "Save all tabs as session" saves the window it was asked from: its three tabs.
        rpc_in(&browser, second, "saveWindow", json!({}));
        let sessions = rpc_in(&browser, SHELL, "ready", json!({}))["sessions"].clone();
        assert_eq!(sessions[0]["count"], 3);
        rpc_in(&browser, SHELL, "saveWindow", json!({}));
        let sessions = rpc_in(&browser, second, "ready", json!({}))["sessions"].clone();
        assert_eq!(
            (sessions[0]["count"].clone(), sessions[1]["count"].clone()),
            (json!(1), json!(3))
        );
    }

    #[test]
    fn every_window_is_saved_where_it_was_and_closing_one_shelves_its_tabs() {
        let db = TempDb::new("windows");
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/", "https://b.example/"]);
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        let place = |x: i32, y: i32| WindowBounds {
            x,
            y,
            width: 1200,
            height: 800,
            maximized: false,
            screen: None,
        };
        fake.script([
            EngineEvent::Ready,
            EngineEvent::WindowChanged {
                window: SHELL,
                bounds: place(10, 40),
            },
        ]);
        fake.replay(&browser);
        // B goes to a window of its own, a little below and right of the first.
        fake.take_calls();
        rpc_in(&browser, SHELL, "moveToWindow", json!({ "id": 3 }));
        let second = ViewId(4);
        let opened = Call::OpenWindow {
            shell_url: pages::SHELL_URL.into(),
            bounds: Some(place(42, 72)),
            view: second,
        };
        assert!(commands(&fake).contains(&opened));
        fake.script([EngineEvent::WindowChanged {
            window: second,
            bounds: place(700, 90),
        }]);
        fake.replay(&browser);
        browser.flush();
        let saved = db.store().session().unwrap();
        let urls = |s: &Session| s.tabs.iter().map(|t| t.url.clone()).collect::<Vec<_>>();
        let x = |s: &Session| s.window.map(|w| w.x);
        assert_eq!(saved.len(), 2);
        let a = vec!["https://a.example/".to_owned()];
        let b = vec!["https://b.example/".to_owned()];
        assert_eq!((x(&saved[0]), urls(&saved[0])), (Some(10), a.clone()));
        assert_eq!((x(&saved[1]), urls(&saved[1])), (Some(700), b));
        // Everything comes back, each window where it was, its tabs in it.
        let again = FakeEngine::new();
        let start = Start {
            session: saved,
            ..Start::default()
        };
        let restored = Browser::new(again.clone(), engines(), memory(), start, no_lists());
        again.script([EngineEvent::Ready]);
        again.replay(&restored);
        let calls = again.take_calls();
        let windows: Vec<(ViewId, Option<i32>)> = (calls.iter())
            .filter_map(|c| match c {
                Call::OpenWindow { view, bounds, .. } => Some((*view, bounds.map(|b| b.x))),
                _ => None,
            })
            .collect();
        assert_eq!(windows, [(ViewId(1), Some(10)), (ViewId(3), Some(700))]);
        let tabs: Vec<(String, ViewId)> = (calls.iter())
            .filter_map(|c| match c {
                Call::CreateView { opts, .. } => Some((opts.url.clone(), opts.window)),
                _ => None,
            })
            .collect();
        let tabs_in = [
            ("https://a.example/".to_owned(), ViewId(1)),
            ("https://b.example/".to_owned(), ViewId(3)),
        ];
        assert_eq!(tabs, tabs_in);
        // Closing a window that is not the last closes its tabs as if by hand: to the shelf.
        fake.script([
            EngineEvent::ViewClosed {
                view: B,
                with_window: false,
            },
            EngineEvent::WindowClosed(second),
        ]);
        fake.replay(&browser);
        browser.flush();
        let saved = db.store().session().unwrap();
        assert_eq!(saved.iter().map(urls).collect::<Vec<_>>(), [a]);
        let shelf = db.store().shelf().unwrap();
        let shelved: Vec<&str> = shelf.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(shelved, ["https://b.example/"]);
        // Closing the last one keeps its tabs for next time.
        fake.script([EngineEvent::ViewClosed {
            view: A,
            with_window: true,
        }]);
        fake.replay(&browser);
        browser.flush();
        assert_eq!(db.store().session().unwrap()[0].tabs.len(), 1);
    }

    #[test]
    fn a_window_switches_spaces_keeping_each_ones_tabs() {
        // D171: the open tabs are the first space, "Main"; switching parks them as they are,
        // and they come back lazily; a deleted space's tabs go to the shelf.
        let db = TempDb::new("spaces");
        let fake = FakeEngine::new();
        let urls = ["https://a.example/", "https://b.example/"];
        let writer = db.store().into_writer();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            writer,
            with_urls(&urls),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["spaces"].as_array().unwrap().len(), 1);
        assert_eq!(state["spaces"][0]["name"], "Main");
        assert_eq!(state["spaces"][0]["current"], true);
        let main = state["spaces"][0]["id"].as_i64().unwrap();
        // A new space: the window shows it, with a new tab; A and B close, not to the shelf.
        fake.take_calls();
        let body = json!({ "name": "Work", "symbol": "💼", "colour": "teal" });
        rpc(&browser, "addSpace", body);
        let calls = commands(&fake);
        assert!(calls.contains(&Call::CloseView(A)));
        assert!(calls.contains(&Call::CloseView(B)));
        let state = rpc_json(&browser, "ready", json!({}));
        let work = &state["spaces"][1];
        assert_eq!(
            (work["name"].as_str(), work["current"].as_bool()),
            (Some("Work"), Some(true))
        );
        assert_eq!(work["symbol"], "💼");
        assert_eq!(state["tabs"].as_array().unwrap().len(), 1);
        assert_eq!(state["tabs"][0]["url"], pages::NEW_TAB_URL);
        browser.flush();
        assert!(db.store().shelf().unwrap().is_empty());
        let saved = db.store().session().unwrap();
        let parked = saved.iter().find(|s| s.parked).unwrap();
        assert_eq!(parked.space, Some(main));
        assert_eq!(
            parked
                .tabs
                .iter()
                .map(|t| t.url.as_str())
                .collect::<Vec<_>>(),
            urls
        );
        // Alt+1: Main again, its tabs back; only the one that showed loads.
        let alt_1 = Key {
            code: VK_1,
            alt: true,
            ..Key::default()
        };
        assert!(browser.on_key(ViewId(4), alt_1));
        let calls = commands(&fake);
        assert!(calls.contains(&Call::CloseView(ViewId(4))));
        let loaded: Vec<&Call> = (calls.iter())
            .filter(|c| matches!(c, Call::Navigate(..)))
            .collect();
        assert_eq!(loaded, [&Call::Navigate(ViewId(5), urls[0].into())]);
        let state = rpc_json(&browser, "ready", json!({}));
        let shown: Vec<&str> = (state["tabs"].as_array().unwrap().iter())
            .filter_map(|t| t["url"].as_str())
            .collect();
        assert_eq!(shown, urls);
        // Work is deleted from here: its new tab page is nothing the shelf keeps. Main is
        // deleted from a new space: its tabs go to the shelf, under its name.
        let work = state["spaces"][1]["id"].as_i64().unwrap();
        rpc(&browser, "deleteSpace", json!({ "id": work }));
        rpc(&browser, "addSpace", json!({}));
        rpc(&browser, "deleteSpace", json!({ "id": main }));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["spaces"].as_array().unwrap().len(), 1);
        // The last space stays.
        let last = state["spaces"][0]["id"].as_i64().unwrap();
        rpc(&browser, "deleteSpace", json!({ "id": last }));
        browser.flush();
        assert_eq!(db.store().spaces().unwrap().len(), 1);
        let shelf = db.store().shelf().unwrap();
        assert_eq!(
            shelf.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            urls
        );
        assert_eq!(shelf[0].trail.as_deref(), Some("🏠 Main"));
    }

    #[test]
    fn a_start_gives_every_window_and_parked_set_a_space_of_its_own() {
        // Saved before spaces, or damaged: no space known, or two sets claiming one.
        let tab = |url: &str| SavedTab {
            url: url.into(),
            ..SavedTab::default()
        };
        let start = Start {
            session: vec![
                Session {
                    tabs: vec![tab("https://a.example/")],
                    space: Some(9),
                    ..Session::default()
                },
                Session {
                    tabs: vec![tab("https://b.example/")],
                    space: Some(9),
                    parked: true,
                    ..Session::default()
                },
            ],
            ..Start::default()
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let state = rpc_json(&browser, "ready", json!({}));
        let names: Vec<&str> = (state["spaces"].as_array().unwrap().iter())
            .filter_map(|s| s["name"].as_str())
            .collect();
        assert_eq!(names, ["Main", "Space 2"]);
        assert_eq!(state["tabs"][0]["url"], "https://a.example/");
        let alt_2 = Key {
            code: VK_1 + 1,
            alt: true,
            ..Key::default()
        };
        assert!(browser.on_key(A, alt_2));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["tabs"][0]["url"], "https://b.example/");
    }

    #[test]
    fn a_closed_windows_space_stays_parked_and_new_windows_take_an_empty_one() {
        let db = TempDb::new("spaces-windows");
        let fake = FakeEngine::new();
        let urls = ["https://a.example/", "https://b.example/"];
        let writer = db.store().into_writer();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            writer,
            with_urls(&urls),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // B goes to a window of its own, in a space of its own, which then closes.
        rpc_in(&browser, SHELL, "moveToWindow", json!({ "id": 3 }));
        let second = ViewId(4);
        let state = rpc_in(&browser, SHELL, "ready", json!({}));
        assert_eq!(state["spaces"].as_array().unwrap().len(), 2);
        assert_eq!(state["spaces"][1]["elsewhere"], true);
        let other = state["spaces"][1]["id"].as_i64().unwrap();
        fake.script([
            EngineEvent::WindowClosing(second),
            EngineEvent::ViewClosed {
                view: B,
                with_window: false,
            },
            EngineEvent::WindowClosed(second),
        ]);
        fake.replay(&browser);
        browser.flush();
        let saved = db.store().session().unwrap();
        let parked = saved.iter().find(|s| s.parked).unwrap();
        assert_eq!(
            (parked.space, parked.tabs[0].url.as_str()),
            (Some(other), urls[1])
        );
        // Ctrl+N: no space is empty, so a new one; its window closes with only a new tab, and
        // the next Ctrl+N takes that space again.
        assert!(browser.on_key(A, ctrl(VK_N)));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["spaces"].as_array().unwrap().len(), 3);
        fake.script([
            EngineEvent::WindowClosing(ViewId(5)),
            EngineEvent::ViewClosed {
                view: ViewId(6),
                with_window: false,
            },
            EngineEvent::WindowClosed(ViewId(5)),
        ]);
        fake.replay(&browser);
        assert!(browser.on_key(A, ctrl(VK_N)));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["spaces"].as_array().unwrap().len(), 3);
        // Switching here to a space another window shows only brings that window forward.
        let third = state["spaces"][2]["id"].as_i64().unwrap();
        fake.take_calls();
        let state = rpc_in(&browser, SHELL, "switchSpace", json!({ "id": third }));
        assert_eq!(state, json!({}));
        assert!(
            commands(&fake)
                .iter()
                .any(|c| matches!(c, Call::ActivateWindow(_)))
        );
        let state = rpc_in(&browser, SHELL, "ready", json!({}));
        let current: Vec<i64> = (state["spaces"].as_array().unwrap().iter())
            .filter(|s| s["current"] == true)
            .filter_map(|s| s["id"].as_i64())
            .collect();
        assert_eq!(current.len(), 1);
        assert_eq!(state["tabs"][0]["url"], urls[0]);
    }

    #[test]
    fn a_closed_window_is_kept_and_ctrl_shift_t_reopens_what_closed_last() {
        let db = TempDb::new("closed-windows");
        let fake = FakeEngine::new();
        let urls = [
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
        ];
        let writer = db.store().into_writer();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            writer,
            with_urls(&urls),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // B (3) goes to a window of its own, which is moved; C (4) is then closed by hand.
        rpc_in(&browser, SHELL, "moveToWindow", json!({ "id": 3 }));
        let second = ViewId(5);
        let bounds = WindowBounds {
            x: 700,
            y: 90,
            width: 1000,
            height: 700,
            maximized: false,
            screen: Some(Rect {
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
            }),
        };
        fake.script([
            EngineEvent::WindowChanged {
                window: second,
                bounds,
            },
            EngineEvent::ViewClosed {
                view: ViewId(4),
                with_window: false,
            },
        ]);
        fake.replay(&browser);
        // The second window closes: its tab goes with it, not to the shelf.
        fake.script([
            EngineEvent::WindowClosing(second),
            EngineEvent::ViewClosed {
                view: B,
                with_window: false,
            },
            EngineEvent::WindowClosed(second),
        ]);
        fake.replay(&browser);
        browser.flush();
        let shelf = db.store().shelf().unwrap();
        assert_eq!(
            shelf.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            [urls[2]]
        );
        let closed = db.store().closed_windows().unwrap();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].session.tabs[0].url, urls[1]);
        assert_eq!(
            closed[0].session.window.unwrap().screen,
            Some([1920, 0, 1920, 1080])
        );
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["closedWindows"][0]["tabs"], 1);
        assert_eq!(state["closedWindows"][0]["url"], urls[1]);
        // Ctrl+Shift+T: the window, closed last, opens where it was, with its tab.
        fake.take_calls();
        let reopen = Key {
            shift: true,
            ..ctrl(VK_T)
        };
        assert!(browser.on_key(A, reopen));
        let calls = commands(&fake);
        let opened = (calls.iter()).find_map(|c| match c {
            Call::OpenWindow { bounds, .. } => Some(*bounds),
            _ => None,
        });
        assert_eq!(opened, Some(Some(bounds)));
        let created = |calls: &[Call]| -> Vec<String> {
            (calls.iter())
                .filter_map(|c| match c {
                    Call::CreateView { opts, .. } => Some(opts.url.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(created(&calls), [urls[1]]);
        browser.flush();
        assert!(db.store().closed_windows().unwrap().is_empty());
        // Again: the tab closed before it.
        assert!(browser.on_key(A, reopen));
        assert_eq!(created(&commands(&fake)), [urls[2]]);
        // Nothing left: nothing opens.
        assert!(browser.on_key(A, reopen));
        assert_eq!(created(&commands(&fake)), Vec::<String>::new());
    }

    #[test]
    fn a_window_whose_close_a_page_cancelled_is_not_kept() {
        let (fake, browser) = started();
        rpc_in(&browser, SHELL, "moveToWindow", json!({ "id": 3 }));
        let second = ViewId(4);
        fake.script([EngineEvent::WindowClosing(second)]);
        fake.replay(&browser);
        // The user acts in it again: the close is over.
        rpc_in(&browser, second, "listHide", json!({}));
        fake.script([EngineEvent::WindowClosed(second)]);
        fake.replay(&browser);
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["closedWindows"],
            json!([])
        );
    }

    #[test]
    fn tabs_and_the_window_are_saved_but_not_the_window_closing_them() {
        let db = TempDb::new("session");
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            with_urls(&["a", "b"]),
            no_lists(),
        );
        let normal = WindowBounds {
            x: 10,
            y: 20,
            width: 1000,
            height: 800,
            maximized: false,
            screen: None,
        };
        fake.script([
            EngineEvent::Ready,
            EngineEvent::TitleChanged {
                view: B,
                title: "Bee".into(),
            },
            EngineEvent::WindowChanged {
                window: SHELL,
                bounds: normal,
            },
            // Maximized: the window keeps the bounds it is restored to.
            EngineEvent::WindowChanged {
                window: SHELL,
                bounds: WindowBounds {
                    x: 0,
                    y: 0,
                    width: 2000,
                    height: 1200,
                    maximized: true,
                    screen: Some(Rect {
                        x: 0,
                        y: 0,
                        width: 2000,
                        height: 1240,
                    }),
                },
            },
        ]);
        fake.replay(&browser);
        // Dragged narrower than the narrowest: the narrowest (D165).
        rpc(&browser, "sidebarWidth", json!({ "width": 100 }));
        assert!(browser.on_key(A, ctrl(VK_TAB)));
        browser.flush();
        let mut session = db.store().session().unwrap().remove(0);
        assert_eq!(session.active, 1);
        // When each was last viewed is kept; the rest as compared below.
        assert!(session.tabs.iter().all(|t| t.last_viewed > 0));
        session.tabs.iter_mut().for_each(|t| t.last_viewed = 0);
        assert_eq!(
            session.tabs[1],
            SavedTab {
                url: "b".into(),
                title: "Bee".into(),
                persona: renegade_personas::FIRST.into(),
                ..SavedTab::default()
            }
        );
        assert_eq!(
            session.window,
            Some(renegade_store::WindowBounds {
                x: 10,
                y: 20,
                width: 1000,
                height: 800,
                maximized: true,
                screen: Some([0, 0, 2000, 1240]),
                strip: Some(false),
                sidebar_width: Some(180),
            })
        );
        // The window closes its tabs: next time they come back.
        fake.script([
            EngineEvent::ViewClosed {
                view: A,
                with_window: true,
            },
            EngineEvent::ViewClosed {
                view: B,
                with_window: true,
            },
        ]);
        fake.replay(&browser);
        browser.flush();
        assert_eq!(db.store().session().unwrap().remove(0).tabs.len(), 2);
    }

    #[test]
    fn the_shell_hidden_as_its_window_closes_saves_no_empty_session() {
        // D163: the window closes its tabs, then Chromium hides the shell's page on its way out,
        // and the page says so (rpc/shown) and re-lays out. Those calls are no sign that the user
        // is back: the session saved stays the one the window had.
        let db = TempDb::new("session-hidden");
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            with_urls(&["a", "b"]),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        browser.flush();
        fake.script([
            EngineEvent::ViewClosed {
                view: A,
                with_window: true,
            },
            EngineEvent::ViewClosed {
                view: B,
                with_window: true,
            },
        ]);
        fake.replay(&browser);
        rpc(&browser, "shown", json!({"shown": false}));
        let layout = json!({"x": 0, "y": 40, "width": 800, "height": 600});
        rpc(&browser, "layout", layout);
        rpc(&browser, "ready", json!({}));
        browser.flush();
        assert_eq!(db.store().session().unwrap().remove(0).tabs.len(), 2);
    }

    #[test]
    fn moving_or_resizing_the_window_touches_no_tab() {
        // Placing tabs follows the shell's layout (rpc/layout) and the engine's own re-placing on
        // a scale change; a window event alone sends the engine nothing.
        let (fake, browser) = started();
        let at = |x: i32, maximized: bool| EngineEvent::WindowChanged {
            window: SHELL,
            bounds: WindowBounds {
                x,
                y: 40,
                width: 1200,
                height: 800,
                maximized,
                screen: None,
            },
        };
        fake.script([at(10, false), at(20, false), at(30, false), at(0, true)]);
        fake.replay(&browser);
        assert!(commands(&fake).is_empty());
    }

    #[test]
    fn closing_a_tab_by_hand_is_saved() {
        let db = TempDb::new("close");
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            with_urls(&["a", "b"]),
            no_lists(),
        );
        fake.script([
            EngineEvent::Ready,
            EngineEvent::ViewClosed {
                view: A,
                with_window: false,
            },
        ]);
        fake.replay(&browser);
        browser.flush();
        let mut session = db.store().session().unwrap().remove(0);
        session.tabs.iter_mut().for_each(|t| t.last_viewed = 0);
        assert_eq!(
            session.tabs,
            [SavedTab {
                url: "b".into(),
                title: String::new(),
                persona: renegade_personas::FIRST.into(),
                ..SavedTab::default()
            }]
        );
    }

    /// A history where a repository is a habit and another site a lesser one, ten days old.
    fn with_history() -> History {
        let pack = r#"{ "sites": [ { "hosts": ["git.example"], "segments": 2 } ] }"#;
        let patterns = renegade_nav::Patterns::from_pack(pack).unwrap();
        let mut history = History::open(Default::default(), patterns);
        let day = 86_400_000;
        let t0 = now() - 10 * day;
        let mut visit = |url: &str, at: i64| {
            history.navigated(99, url, "tabs", None, Kind::Link, true, at);
            history.closed(99, at + 60_000);
        };
        for n in 0..5 {
            visit("https://git.example/me/diskvibe", t0 + n * day);
        }
        visit("https://disks.example/", t0);
        visit("https://disks.example/b", t0);
        history
    }

    #[test]
    fn the_address_bar_lists_what_was_typed_and_opens_the_row_chosen() {
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["https://news.example/".into()],
            history: with_history(),
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.take_calls();
        const LIST: ViewId = ViewId(3);
        let anchor = json!({ "x": 300.4, "y": 40, "width": 600 });
        let suggest = |text: &str| {
            rpc_json(
                &browser,
                "suggest",
                json!({ "text": text, "anchor": anchor }),
            )
        };
        let rows = |reply: &Value| -> Vec<String> {
            let rows = reply["rows"].as_array().unwrap().iter();
            rows.map(|row| row["url"].as_str().unwrap().to_owned())
                .collect()
        };
        // The habit first. The list's window is made, placed under the address bar and shown.
        let reply = suggest("disk");
        assert_eq!(
            rows(&reply),
            ["https://git.example/me/diskvibe", "https://disks.example/"]
        );
        let bounds = Rect {
            x: 300,
            y: 40,
            width: 600,
            height: 2 * 32 + 8,
        };
        assert_eq!(
            commands(&fake),
            [
                Call::CreatePopup {
                    window: SHELL,
                    view: LIST,
                    url: omnibox::LIST_URL.into()
                },
                Call::SetBounds(LIST, bounds),
                Call::SetVisible(LIST, true),
            ]
        );
        // The list's page asks for its rows once it has loaded.
        let ready = rpc_json(&browser, "listReady", json!({}));
        assert_eq!(ready["rows"].as_array().unwrap().len(), 2);
        // The arrow keys chose row two, Enter opens it in the showing tab, and the list goes.
        // The shell hears which row it is, to say it to a screen reader.
        let chosen = rpc_json(&browser, "listSelect", json!({ "index": 1 }));
        assert_eq!(chosen["row"]["url"], "https://disks.example/");
        rpc(&browser, "go", json!({ "text": "disk", "row": 1 }));
        let calls = commands(&fake);
        assert!(calls.contains(&Call::Navigate(A, "https://disks.example/".into())));
        assert!(calls.contains(&Call::SetVisible(LIST, false)));
        // The pick is learned: for "disk", that site now comes first. Its inline completion
        // finishes the address it starts.
        assert_eq!(rows(&suggest("disk"))[0], "https://disks.example/");
        let reply = suggest("git.ex");
        assert_eq!(reply["inline"], "ample/me/diskvibe");
        // Enter with the completion showing opens row one; nothing typed lists nothing.
        rpc(
            &browser,
            "go",
            json!({ "text": "git.example/me/diskvibe", "row": 0 }),
        );
        assert!(
            commands(&fake).contains(&Call::Navigate(A, "https://git.example/me/diskvibe".into()))
        );
        assert_eq!(rows(&suggest("")), Vec::<String>::new());
        // A destination open in another tab is a row like any other: picking it navigates the
        // showing tab (no "Switch to tab", D91).
        fake.script([EngineEvent::OpenRequested {
            opener: A,
            url: "https://git.example/me/diskvibe/pulls".into(),
            background: true,
        }]);
        fake.replay(&browser);
        fake.script([EngineEvent::AddressChanged {
            view: ViewId(4),
            url: "https://git.example/me/diskvibe/pulls".into(),
        }]);
        fake.replay(&browser);
        let reply = suggest("diskvibe");
        assert_eq!(reply["rows"][0]["kind"], "destination");
        assert!(reply["rows"][0].get("switch").is_none());
        fake.take_calls();
        rpc(&browser, "listPick", json!({ "index": 0 }));
        let calls = commands(&fake);
        assert!(!calls.contains(&Call::SetVisible(ViewId(4), true)));
        assert!(calls.contains(&Call::Navigate(A, "https://git.example/me/diskvibe".into())));
        // Typing what lists nothing, then Enter: what was typed, as before.
        rpc(&browser, "go", json!({ "text": "zzz", "row": null }));
        let calls = commands(&fake);
        let searched = |call: &Call| matches!(call, Call::Navigate(_, url) if url.contains("zzz"));
        assert!(calls.iter().any(searched));
    }

    #[test]
    fn commands_and_search_suggestions_come_after_the_places() {
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["https://news.example/".into()],
            history: with_history(),
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let anchor = json!({ "x": 300, "y": 40, "width": 600 });
        let suggest = |text: &str| {
            let body = json!({ "text": text, "anchor": anchor });
            let reply = rpc_json(&browser, "suggest", body);
            let rows = reply["rows"].as_array().unwrap().iter();
            let row = |r: &Value| format!("{} {}", r["kind"].as_str().unwrap(), r["title"]);
            rows.map(row).collect::<Vec<String>>()
        };
        // `>` lists every command and nothing else; a command's word lists it after the places.
        let all = suggest(">");
        assert!(all.len() == 9 && all.iter().all(|r| r.starts_with("command ")));
        assert_eq!(
            suggest("> burn"),
            [r#"command "Open this page in a burner tab""#]
        );
        assert_eq!(suggest("settings"), [r#"command "Open settings""#]);
        // Picking one does it: the settings, in a tab of their own.
        let tabs = |b: &Browser<FakeEngine>| rpc_json(b, "ready", json!({}))["tabs"].clone();
        let before = tabs(&browser).as_array().unwrap().len();
        rpc(&browser, "go", json!({ "text": "settings", "row": 0 }));
        assert_eq!(tabs(&browser).as_array().unwrap().len(), before + 1);
        // Search suggestions are off by default: typing sends nothing.
        fake.take_calls();
        suggest("laptop");
        let fetched = |calls: Vec<Call>| -> Vec<(u64, String)> {
            (calls.into_iter())
                .filter_map(|call| match call {
                    Call::Fetch { id, url } => Some((id, url)),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(fetched(fake.take_calls()), []);
        // Turned on in Settings: what would be searched for is asked of the search engine, an
        // address never is.
        let on = settings_request(
            "setSuggestions",
            json!({ "on": true }),
            "renegade://settings/",
            true,
        );
        assert_eq!(browser.on_page_request(on).status, 200);
        suggest("example.org");
        assert_eq!(fetched(fake.take_calls()), []);
        assert_eq!(
            suggest("disk"),
            [
                r#"destination "diskvibe""#,
                r#"destination "disks.example""#,
            ]
        );
        let asked = fetched(fake.take_calls());
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].1, "https://duckduckgo.com/ac/?q=disk&type=list");
        // A late answer (typing went on) is dropped; the last one's plain completions go
        // below, never a sponsored or trending entry, and the shell hears the new row count.
        suggest("laptop");
        let (late, latest) = (asked[0].0, fetched(fake.take_calls())[0].0);
        let body = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/suggest/opensearch-marked.json"),
        )
        .unwrap();
        let answer = |id| EngineEvent::Fetched {
            id,
            result: Ok(body.clone()),
        };
        fake.script([answer(late)]);
        fake.replay(&browser);
        assert_eq!(
            rpc_json(&browser, "listReady", json!({}))["rows"],
            json!([])
        );
        fake.script([answer(latest)]);
        fake.replay(&browser);
        let rows = rpc_json(&browser, "listReady", json!({}))["rows"].clone();
        let titles: Vec<&str> = (rows.as_array().unwrap().iter())
            .map(|r| r["title"].as_str().unwrap())
            .collect();
        assert_eq!(
            titles,
            ["laptop deals", "laptop stand", "laptop for students"]
        );
        assert!(
            rows.as_array()
                .unwrap()
                .iter()
                .all(|r| r["kind"] == "search")
        );
        assert!(pushed(&fake).contains(&json!({ "type": "listRows", "count": 3 })));
        // Picking one searches for it.
        rpc(&browser, "go", json!({ "text": "laptop", "row": 1 }));
        let search = "https://duckduckgo.com/?q=laptop%20stand";
        assert!(
            commands(&fake)
                .iter()
                .any(|c| matches!(c, Call::Navigate(_, url) if url.starts_with(search)))
        );
    }

    #[test]
    fn a_place_used_in_two_personas_lists_and_opens_in_each() {
        let identity = renegade_personas::IdentityPack::from_json(include_str!(
            "../../../packs/identity/characters.json"
        ))
        .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let work =
            Persona::new(&identity, Some("Work"), false, std::slice::from_ref(&first)).unwrap();
        let mut history = History::open(Default::default(), renegade_nav::Patterns::default());
        let t0 = now() - 5 * 86_400_000;
        for (n, persona) in [&first.id, &first.id, &first.id, &work.id, &work.id]
            .into_iter()
            .enumerate()
        {
            let at = t0 + n as i64 * 3_600_000;
            let url = "https://mail.example/";
            history.navigated(99, url, persona, None, Kind::Link, true, at);
            history.closed(99, at + 60_000);
        }
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["https://news.example/".into()],
            history,
            personas: vec![first.clone(), work.clone()],
            ..Start::default()
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        // Signed in at work as someone the page named: that row says so.
        browser.state.lock().unwrap().accounts.insert(
            (work.id.clone(), "mail.example".into()),
            "ana@work.example".into(),
        );
        let body = json!({ "text": "mail", "anchor": { "x": 0, "y": 40, "width": 600 } });
        let reply = rpc_json(&browser, "suggest", body);
        let labels: Vec<&Value> = (reply["rows"].as_array().unwrap().iter())
            .map(|r| &r["persona"])
            .collect();
        assert_eq!(labels, [&json!("Me"), &json!("ana@work.example")]);
        // The showing tab is Me's: the work row opens in a new tab of the work persona.
        fake.take_calls();
        rpc(&browser, "go", json!({ "text": "mail", "row": 1 }));
        let made = fake.take_calls().into_iter().find_map(|call| match call {
            Call::CreateView { opts, .. } => Some(opts),
            _ => None,
        });
        let made = made.expect("a new tab");
        assert_eq!(
            (made.url.as_str(), made.persona.as_str()),
            ("https://mail.example/", work.id.as_str())
        );
        // Back on Me's tab, Me's row opens in it, as any row does.
        rpc(&browser, "select", json!({ "id": A.0 }));
        rpc_json(&browser, "suggest", json!({ "text": "mail", "anchor": {} }));
        rpc(&browser, "go", json!({ "text": "mail", "row": 0 }));
        assert!(
            fake.take_calls()
                .iter()
                .any(|c| matches!(c, Call::Navigate(_, url) if url == "https://mail.example/"))
        );
    }

    #[test]
    fn shift_delete_and_never_suggest_take_places_out_of_the_list() {
        let db = TempDb::new("never");
        let fake = FakeEngine::new();
        let start = Start {
            urls: vec!["https://news.example/".into()],
            history: with_history(),
            ..Start::default()
        };
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let urls = |reply: &Value| -> Vec<String> {
            (reply["rows"].as_array().unwrap().iter())
                .map(|row| row["url"].as_str().unwrap().to_owned())
                .collect()
        };
        let body = json!({ "text": "disk", "anchor": { "x": 0, "y": 40, "width": 600 } });
        let reply = rpc_json(&browser, "suggest", body.clone());
        assert_eq!(
            urls(&reply),
            ["https://git.example/me/diskvibe", "https://disks.example/"]
        );
        // Shift+Delete on row two: gone, and the rows come back without it.
        let reply = rpc_json(&browser, "listRemove", json!({ "index": 1 }));
        assert_eq!(urls(&reply), ["https://git.example/me/diskvibe"]);
        // "Never suggest this site" on what is left: the list is empty, the shell is told, and
        // the choice is kept.
        fake.take_calls();
        rpc(&browser, "listNever", json!({ "index": 0 }));
        assert!(pushed(&fake).contains(&json!({ "type": "listRows", "count": 0 })));
        assert!(urls(&rpc_json(&browser, "suggest", body.clone())).is_empty());
        browser.flush();
        assert_eq!(
            db.store().get(NEVER_SUGGEST).unwrap().as_deref(),
            Some("git.example")
        );
        // Settings › History lists it, and suggests it again.
        let ask = |command: &str, body: Value| {
            let request = settings_request(command, body, "renegade://settings/", true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        assert_eq!(
            ask("get", json!({}))["history"]["never"],
            json!(["git.example"])
        );
        assert_eq!(
            ask("suggestAgain", json!({ "site": "git.example" }))["ok"],
            true
        );
        assert_eq!(
            urls(&rpc_json(&browser, "suggest", body)),
            ["https://git.example/me/diskvibe"]
        );
        // A row that is not a place (an open tab, a command) is left alone.
        let reply = rpc_json(&browser, "suggest", json!({ "text": ">", "anchor": {} }));
        let commands = reply["rows"].as_array().unwrap().len();
        let reply = rpc_json(&browser, "listRemove", json!({ "index": 0 }));
        assert_eq!(reply["rows"].as_array().unwrap().len(), commands);
    }

    #[test]
    fn visits_are_kept_with_how_they_began() {
        let db = TempDb::new("history");
        let fake = FakeEngine::new();
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: vec![SavedTab {
                    url: "https://saved.example/".into(),
                    title: "Saved".into(),
                    persona: renegade_personas::FIRST.into(),
                    ..SavedTab::default()
                }],
                active: 0,
                ..Session::default()
            }],
            urls: vec!["https://line.example/".into()],
            ..Start::default()
        };
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        let address = |view, url: &str| EngineEvent::AddressChanged {
            view,
            url: url.into(),
        };
        // The saved tab (A) loads hidden, the command line's (B) shows.
        fake.script([
            EngineEvent::Ready,
            address(A, "https://saved.example/"),
            address(B, "https://line.example/"),
            EngineEvent::TitleChanged {
                view: B,
                title: "Line".into(),
            },
        ]);
        fake.replay(&browser);
        rpc(&browser, "go", json!({ "text": "https://typed.example/" }));
        fake.script([address(B, "https://typed.example/")]);
        fake.replay(&browser);
        rpc(&browser, "reload", json!({}));
        // The reload's own address report is no visit of its own; a page that is not on the web
        // is none at all.
        fake.script([
            address(B, "https://typed.example/"),
            address(B, "renegade://newtab/"),
        ]);
        fake.replay(&browser);
        rpc(&browser, "select", json!({ "id": A.0 }));
        browser.flush();
        let store = db.store();
        let history = store.history().unwrap();
        let mut kept = Vec::new();
        for destination in &history.destinations {
            for visit in store.visits(destination.id).unwrap() {
                kept.push((destination.prefix.clone(), visit.kind));
            }
        }
        kept.sort();
        let expected = [
            ("line.example", "link"),
            ("saved.example", "restored"),
            ("typed.example", "chosen"),
            ("typed.example", "reload"),
        ];
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|(p, k)| (p.to_string(), k.to_string()))
            .collect();
        assert_eq!(kept, expected);
        let line = history
            .urls
            .iter()
            .find(|u| u.url == "https://line.example/");
        assert_eq!(line.unwrap().title, "Line");
    }

    #[test]
    fn only_the_settings_pages_may_read_or_change_settings() {
        let (fake, browser) = started();
        let ask = |command: &str, body: Value, frame: &str, main: bool| {
            browser.on_page_request(settings_request(command, body, frame, main))
        };
        // Another renegade:// page, a frame inside a page, a page of another host: refused.
        assert_eq!(ask("get", json!({}), "renegade://test/", true).status, 403);
        assert_eq!(
            ask("get", json!({}), "renegade://settings/", false).status,
            403
        );
        assert_eq!(
            ask("setSearchEngine", json!({"id": "mojeek"}), "", true).status,
            403
        );
        assert_eq!(
            ask(
                "setSearchEngine",
                json!({"id": "mojeek"}),
                "https://evil.test/",
                true
            )
            .status,
            403
        );
        // The settings page itself.
        let reply = ask("get", json!({}), "renegade://settings/", true);
        let got: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(got["searchEngine"], "duckduckgo");
        assert!(got["engines"].as_array().unwrap().len() > 1);
        let set = |id: &str| -> Value {
            serde_json::from_slice(
                &ask(
                    "setSearchEngine",
                    json!({ "id": id }),
                    "renegade://settings/",
                    true,
                )
                .body,
            )
            .unwrap()
        };
        assert_eq!(set("nonsense")["error"], "unknown search engine");
        assert_eq!(set("mojeek")["ok"], true);
        // The address bar now searches there.
        rpc(&browser, "go", json!({ "text": "two words" }));
        let calls = commands(&fake);
        assert!(
            matches!(&calls[0], Call::Navigate(A, url) if url.starts_with("https://www.mojeek.com/"))
        );
    }

    #[test]
    fn the_settings_button_opens_settings_once() {
        let (fake, browser) = started();
        // A tab showing another address on the settings host is not the settings page (the
        // hand-check page's refused form leaves one).
        fake.script([EngineEvent::AddressChanged {
            view: A,
            url: "renegade://settings/rpc/setSearchEngine".into(),
        }]);
        fake.replay(&browser);
        rpc(&browser, "openSettings", json!({}));
        let calls = commands(&fake);
        assert!(
            matches!(&calls[0], Call::CreateView { opts, .. } if opts.url == pages::SETTINGS_URL)
        );
        rpc(&browser, "openSettings", json!({}));
        assert!(
            !commands(&fake)
                .iter()
                .any(|c| matches!(c, Call::CreateView { .. }))
        );
        // The site card's Manage: the open settings tab goes to a section; an odd one is ignored.
        rpc(&browser, "openSettings", json!({ "section": "s-vault" }));
        let to = format!("{}#s-vault", pages::SETTINGS_URL);
        assert!(
            commands(&fake)
                .iter()
                .any(|c| matches!(c, Call::Navigate(_, url) if *url == to))
        );
        rpc(&browser, "openSettings", json!({ "section": "x\"><" }));
        assert!(
            !commands(&fake)
                .iter()
                .any(|c| matches!(c, Call::Navigate(..)))
        );
    }

    fn plain(code: u16) -> Key {
        Key {
            code,
            ..Key::default()
        }
    }

    fn last_state(fake: &FakeEngine) -> Value {
        pushed(fake)
            .into_iter()
            .rev()
            .find(|e| e["type"] == "state")
            .unwrap_or(Value::Null)
    }

    #[test]
    fn page_commands_go_to_the_showing_tab_wherever_the_keyboard_is() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        // From the shell: the find bar and print preview need the tab to have the keyboard.
        assert!(browser.on_key(SHELL, ctrl(VK_F)));
        assert_eq!(
            commands(&fake),
            [Call::Focus(A), Call::PageCommand(A, PageCommand::Find)]
        );
        assert!(browser.on_key(A, ctrl(VK_P)));
        assert_eq!(
            commands(&fake),
            [Call::Focus(A), Call::PageCommand(A, PageCommand::Print)]
        );
        assert!(browser.on_key(SHELL, ctrl(VK_OEM_PLUS)));
        assert_eq!(commands(&fake), [Call::PageCommand(A, PageCommand::ZoomIn)]);
    }

    #[test]
    fn the_zoom_shows_and_goes_back_to_100() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        fake.script([EngineEvent::ZoomChanged {
            view: A,
            percent: 125,
        }]);
        fake.replay(&browser);
        assert_eq!(last_state(&fake)["tabs"][0]["zoom"], 125);
        rpc(&browser, "zoomReset", json!({}));
        assert_eq!(
            commands(&fake),
            [Call::PageCommand(A, PageCommand::ZoomReset)]
        );
    }

    #[test]
    fn the_title_bar_buttons_reach_their_window_and_it_shows_maximized() {
        let (fake, browser) = started();
        let ready = rpc(&browser, "ready", json!({}));
        let state: Value = serde_json::from_slice(&ready.body).unwrap_or_default();
        assert_eq!(state["maximized"], false);
        fake.take_calls();
        for (button, sent) in [
            ("minimize", WindowButton::Minimize),
            ("maximize", WindowButton::Maximize),
            ("close", WindowButton::Close),
        ] {
            rpc(&browser, "windowButton", json!({ "button": button }));
            assert_eq!(commands(&fake), [Call::WindowButton(SHELL, sent)]);
        }
        let refused = rpc(&browser, "windowButton", json!({ "button": "explode" }));
        assert!(String::from_utf8_lossy(&refused.body).contains("no such button"));
        assert!(commands(&fake).is_empty());
        let bounds = WindowBounds {
            x: 0,
            y: 0,
            width: 1200,
            height: 800,
            maximized: true,
            screen: None,
        };
        fake.script([EngineEvent::WindowChanged {
            window: SHELL,
            bounds,
        }]);
        fake.replay(&browser);
        assert_eq!(last_state(&fake)["maximized"], true);
    }

    #[test]
    fn f11_puts_the_window_in_full_screen_and_esc_or_f11_takes_it_out() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        assert!(browser.on_key(A, plain(VK_F11)));
        let calls = fake.take_calls();
        assert!(calls.contains(&Call::SetFullscreen(SHELL, true)));
        assert!(calls.iter().any(
            |c| matches!(c, Call::RunScript(SHELL, js) if js.contains(r#""fullscreen":true"#))
        ));
        // Esc leaves, and the page still gets the key.
        assert!(!browser.on_key(A, plain(VK_ESCAPE)));
        assert_eq!(commands(&fake), [Call::SetFullscreen(SHELL, false)]);
        assert!(!browser.on_key(A, plain(VK_ESCAPE)));
        assert!(commands(&fake).is_empty());
        assert!(browser.on_key(A, plain(VK_F11)));
        assert!(browser.on_key(A, plain(VK_F11)));
        assert_eq!(
            commands(&fake),
            [
                Call::SetFullscreen(SHELL, true),
                Call::SetFullscreen(SHELL, false)
            ]
        );
    }

    #[test]
    fn a_page_in_full_screen_takes_the_window_with_it() {
        let (fake, browser) = started();
        let full =
            |view: ViewId, fullscreen: bool| EngineEvent::FullscreenChanged { view, fullscreen };
        fake.script([full(A, true)]);
        fake.replay(&browser);
        assert_eq!(commands(&fake), [Call::SetFullscreen(SHELL, true)]);
        // F11 ends it; the window follows once the page has left.
        assert!(browser.on_key(A, plain(VK_F11)));
        assert_eq!(commands(&fake), [Call::ExitPageFullscreen(A)]);
        fake.script([full(A, false)]);
        fake.replay(&browser);
        assert_eq!(commands(&fake), [Call::SetFullscreen(SHELL, false)]);
        // Inside F11's full screen the window stays as it is.
        assert!(browser.on_key(A, plain(VK_F11)));
        fake.script([full(A, true), full(A, false)]);
        fake.replay(&browser);
        assert_eq!(commands(&fake), [Call::SetFullscreen(SHELL, true)]);
        assert!(!browser.on_key(A, plain(VK_ESCAPE)));
        fake.take_calls();
        // A page in full screen that is switched away from leaves it; one that closes too.
        fake.script([full(A, true)]);
        fake.replay(&browser);
        assert!(browser.on_key(A, ctrl(VK_TAB)));
        assert!(commands(&fake).contains(&Call::ExitPageFullscreen(A)));
        fake.script([
            full(B, true),
            EngineEvent::ViewClosed {
                view: B,
                with_window: false,
            },
        ]);
        fake.replay(&browser);
        assert!(commands(&fake).contains(&Call::SetFullscreen(SHELL, false)));
    }

    #[test]
    fn downloads_are_kept_listed_and_acted_on_only_when_it_makes_sense() {
        use renegade_engine::DownloadState;
        let db = TempDb::new("downloads");
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/page", "https://b.example/"]);
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        // Nothing downloaded yet this run: no toolbar button.
        assert!(last_state(&fake)["downloads"].is_null());
        fake.take_calls();
        let download = |id: u32, received: u64, state: DownloadState| {
            EngineEvent::Download(Download {
                id,
                view: A,
                url: format!("https://files.example/file{id}.txt"),
                mime: "text/plain".into(),
                name: format!("file{id}.txt"),
                path: format!("file{id}.txt").into(),
                received,
                total: 100,
                speed: 10,
                paused: false,
                state,
            })
        };
        fake.script([
            download(7, 10, DownloadState::InProgress),
            download(7, 100, DownloadState::Done),
            download(8, 5, DownloadState::InProgress),
            download(9, 5, DownloadState::Failed),
        ]);
        fake.replay(&browser);
        let state = last_state(&fake);
        assert_eq!(state["downloads"]["running"], 1);
        assert_eq!(state["downloads"]["newest"]["name"], "file9.txt");
        // The page's list: newest first, the site of the page it came from.
        let page = |command: &str, body: Value| {
            let mut request = settings_request(command, body, pages::DOWNLOADS_URL, true);
            request.url = format!("{}rpc/{command}", pages::DOWNLOADS_URL);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        let list = page("list", json!({}))["downloads"].clone();
        let ids: Vec<i64> = (list.as_array().unwrap().iter())
            .map(|d| d["id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, [3, 2, 1]);
        assert_eq!(list[2]["site"], "a.example");
        assert_eq!(list[2]["state"], "done");
        browser.flush();
        let kept = db.store().downloads(0).unwrap();
        assert_eq!(kept.len(), 3);
        let act = |id: i64, action: &str| page("act", json!({ "id": id, "action": action }));
        assert_eq!(act(1, "open")["ok"], true);
        assert_eq!(act(1, "show")["ok"], true);
        assert_eq!(act(2, "pause")["ok"], true);
        assert_eq!(act(2, "cancel")["ok"], true);
        assert_eq!(
            commands(&fake),
            [
                Call::OpenDownload("file7.txt".into(), false),
                Call::OpenDownload("file7.txt".into(), true),
                Call::DownloadAction(8, DownloadAction::Pause),
                Call::DownloadAction(8, DownloadAction::Cancel),
            ]
        );
        // Not finished, not running, not paused, not known: nothing happens.
        assert!(act(2, "open")["error"].is_string());
        assert!(act(2, "remove")["error"].is_string());
        assert!(act(2, "resume")["error"].is_string());
        assert!(act(1, "cancel")["error"].is_string());
        assert!(act(1, "retry")["error"].is_string());
        assert!(act(99, "show")["error"].is_string());
        assert!(act(1, "delete")["error"].is_string());
        assert!(commands(&fake).is_empty());
        // A retry downloads it again from its tab; the new one takes its place.
        assert_eq!(act(3, "retry")["ok"], true);
        assert_eq!(
            commands(&fake),
            [Call::StartDownload(
                A,
                "https://files.example/file9.txt".into()
            )]
        );
        // Removed from the list: kept as removed, the file untouched.
        assert_eq!(act(1, "remove")["ok"], true);
        let list = page("list", json!({ "check": true }))["downloads"].clone();
        assert_eq!(list.as_array().unwrap().len(), 1);
        browser.flush();
        let states: Vec<_> = (db.store().downloads(0).unwrap().iter())
            .map(|d| (d.id, d.state))
            .collect();
        use renegade_store::DownloadStatus::*;
        // (Read as at a start: the running one counts as failed there.)
        assert_eq!(states, [(3, Removed), (2, Failed), (1, Removed)]);
        // Clear history: not what runs.
        assert_eq!(
            page("clear", json!({ "days": 0 }))["error"],
            "not a number of days"
        );
        assert_eq!(page("clear", json!({}))["ok"], true);
        assert_eq!(
            page("list", json!({}))["downloads"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // Another page cannot ask.
        let mut request = settings_request("list", json!({}), "renegade://settings/", true);
        request.url = format!("{}rpc/list", pages::DOWNLOADS_URL);
        assert_eq!(browser.on_page_request(request).status, 403);
    }

    #[test]
    fn ctrl_j_opens_the_downloads_page_once() {
        let (_, browser) = started();
        let key = Key {
            code: VK_J,
            ctrl: true,
            shift: false,
            alt: false,
        };
        for _ in 0..2 {
            assert!(browser.on_key(A, key));
        }
        let urls: Vec<String> = (rpc_json(&browser, "ready", json!({}))["tabs"]
            .as_array()
            .unwrap()
            .iter())
        .map(|t| t["url"].as_str().unwrap_or_default().to_owned())
        .collect();
        assert_eq!(
            urls.iter()
                .filter(|u| u.as_str() == pages::DOWNLOADS_URL)
                .count(),
            1
        );
    }

    #[test]
    fn pack_updates_ask_the_source_at_start_and_switch_off_in_settings() {
        let db = TempDb::new("pack-updates");
        let fake = FakeEngine::new();
        let source = Some("http://packs.test/".to_owned());
        let packs = Packs::open(db.0.join("packs"), source, true).unwrap();
        let start = Start {
            packs: Some(packs),
            ..with_urls(&["a"])
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let fetched: Vec<String> = fake
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Fetch { url, .. } => Some(url),
                _ => None,
            })
            .collect();
        assert!(fetched.contains(&"http://packs.test/sites/manifest.json".to_owned()));
        assert!(fetched.contains(&"http://packs.test/sites/manifest.json.sig".to_owned()));
        let settings = |command: &str, body: Value| {
            let request = settings_request(command, body, "renegade://settings/", true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        let got = settings("get", json!({}));
        assert_eq!(
            (got["packs"]["on"].clone(), got["packs"]["source"].clone()),
            (json!(true), json!(true))
        );
        assert_eq!(
            settings("setPackUpdates", json!({ "on": false }))["ok"],
            true
        );
        assert_eq!(settings("get", json!({}))["packs"]["on"], false);
        browser.flush();
        assert_eq!(db.store().get(packs::UPDATES).unwrap(), Some(false));
    }

    #[test]
    fn the_history_keeps_visits_for_its_period_and_records_nothing_when_off() {
        let db = TempDb::new("retention");
        let pack = r#"{ "sites": [] }"#;
        let patterns = || renegade_nav::Patterns::from_pack(pack).unwrap();
        // A visit 100 days old, one 10 days old.
        let mut history = History::open(Default::default(), patterns());
        for (url, age) in [("https://old.example/", 100), ("https://new.example/", 10)] {
            let at = now() - age * DAY_MS;
            history.navigated(9, url, "tabs", None, Kind::Link, true, at);
            history.closed(9, at + 60_000);
        }
        let writer = db.store().into_writer();
        writer.save_history(history.take_writes());
        drop(writer);
        let start = Start {
            history: History::open(db.store().history().unwrap(), patterns()),
            history_days: Some(90),
            ..with_urls(&["https://a.example/"])
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        browser.flush();
        let kept = |db: &TempDb| -> Vec<String> {
            let urls = db.store().history().unwrap().urls;
            urls.into_iter().map(|u| u.url).collect()
        };
        // At start, what is past 90 days is gone for good, its page with it.
        assert_eq!(kept(&db), ["https://new.example/"]);
        let ask = |command: &str, body: Value, frame: &str| {
            let reply = browser.on_page_request(settings_request(command, body, frame, true));
            let json = serde_json::from_slice::<Value>(&reply.body).unwrap_or(Value::Null);
            (reply.status, json)
        };
        let settings = "renegade://settings/";
        let got = ask("get", json!({}), settings).1;
        assert_eq!(
            got["history"],
            json!({ "on": true, "days": "90", "never": [] })
        );
        // Only the settings page changes it, and only to a period it offers.
        assert_eq!(
            ask("setHistory", json!({ "on": false }), "renegade://test/").0,
            403
        );
        let reply = ask("setHistory", json!({ "days": "1000" }), settings).1;
        assert!(reply["error"].is_string());
        // Off: a page visited now is not recorded.
        assert_eq!(
            ask("setHistory", json!({ "on": false }), settings).1["ok"],
            true
        );
        let tab = ViewId(2);
        fake.script([EngineEvent::AddressChanged {
            view: tab,
            url: "https://b.example/".into(),
        }]);
        fake.replay(&browser);
        fake.script([EngineEvent::ViewClosed {
            view: tab,
            with_window: false,
        }]);
        fake.replay(&browser);
        browser.flush();
        assert_eq!(kept(&db), ["https://new.example/"]);
        // A shorter period deletes at once what is older.
        assert_eq!(
            ask("setHistory", json!({ "days": "7" }), settings).1["ok"],
            true
        );
        browser.flush();
        assert!(kept(&db).is_empty());
        let store = db.store();
        assert_eq!(store.get(HISTORY_ON).unwrap(), Some(false));
        assert_eq!(store.get(HISTORY_DAYS).unwrap().as_deref(), Some("7"));
        assert_eq!(history_days("forever"), Some(None));
        assert_eq!(history_days("90"), Some(Some(90)));
        assert_eq!(history_days("91"), None);
    }

    #[test]
    fn secure_dns_follows_its_setting_and_only_the_settings_page_changes_it() {
        let db = TempDb::new("secure-dns");
        let fake = FakeEngine::new();
        let start = Start {
            secure_dns: true,
            ..with_urls(&["a"])
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        assert_eq!(fake.take_calls()[0], Call::SetSecureDns(true));
        let ask = |body: Value, frame: &str| {
            let reply =
                browser.on_page_request(settings_request("setSecureDns", body, frame, true));
            (
                reply.status,
                serde_json::from_slice::<Value>(&reply.body).unwrap_or(Value::Null),
            )
        };
        assert_eq!(ask(json!({"on": false}), "renegade://test/").0, 403);
        assert!(ask(json!({"on": "no"}), "renegade://settings/").1["error"].is_string());
        assert!(fake.take_calls().is_empty());
        assert_eq!(
            ask(json!({"on": false}), "renegade://settings/").1["ok"],
            true
        );
        assert!(fake.take_calls().contains(&Call::SetSecureDns(false)));
        let got = browser.on_page_request(settings_request(
            "get",
            json!({}),
            "renegade://settings/",
            true,
        ));
        let got: Value = serde_json::from_slice(&got.body).unwrap();
        assert_eq!(got["secureDns"], false);
        browser.flush();
        assert_eq!(db.store().get(SECURE_DNS).unwrap(), Some(false));
    }

    #[test]
    fn sites_kept_running_reach_the_engine_and_are_saved() {
        let db = TempDb::new("keep-running");
        let fake = FakeEngine::new();
        let start = Start {
            keep_running: vec!["example.org".into()],
            ..with_urls(&["a"])
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        assert!(
            fake.take_calls()
                .contains(&Call::KeepRunning(vec!["example.org".into()]))
        );
        let set = |site: &str, on: bool| {
            let body = json!({ "site": site, "on": on });
            let reply = browser.on_page_request(settings_request(
                "setKeepRunning",
                body,
                "renegade://settings/",
                true,
            ));
            serde_json::from_slice::<Value>(&reply.body).unwrap()
        };
        // A host or a URL counts as its site.
        assert_eq!(
            set("https://music.example.co.uk/play", true)["keepRunning"],
            json!(["example.co.uk", "example.org"])
        );
        assert_eq!(
            set("www.example.org", false)["keepRunning"],
            json!(["example.co.uk"])
        );
        assert!(set("", true)["error"].is_string());
        let calls = fake.take_calls();
        assert_eq!(
            calls.last(),
            Some(&Call::KeepRunning(vec!["example.co.uk".into()]))
        );
        browser.flush();
        assert_eq!(
            db.store().get(KEEP_RUNNING).unwrap().as_deref(),
            Some("example.co.uk")
        );
    }

    /// The engine's report of requests `view` made, with their verdicts.
    fn requests(view: ViewId, made: &[(&str, Verdict)]) -> EngineEvent {
        EngineEvent::Requests {
            view,
            requests: made
                .iter()
                .map(|(url, verdict)| {
                    let request = Request {
                        view: Some(view),
                        url: (*url).into(),
                        method: "GET".into(),
                        source: "https://www.news.example".into(),
                        page: "https://www.news.example/story".into(),
                        kind: renegade_engine::ResourceKind::Script,
                        identity: String::new(),
                        referrer: String::new(),
                    };
                    (request, verdict.clone())
                })
                .collect(),
        }
    }

    pub(super) fn rpc_json(browser: &Browser<FakeEngine>, command: &str, body: Value) -> Value {
        serde_json::from_slice(&rpc(browser, command, body).body).unwrap()
    }

    #[test]
    fn scrub_clears_the_sites_origins_in_the_tabs_persona_then_reloads() {
        let fake = FakeEngine::new();
        let start = with_urls(&["https://www.a.example/page"]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([
            EngineEvent::Ready,
            requests(
                A,
                &[
                    ("https://cdn.a.example/x.js", Verdict::Allow),
                    ("https://other.example/y.js", Verdict::Allow),
                ],
            ),
        ]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        // One click: the "Dev refresh" preset, for both origins of the site the page used.
        let reply = rpc_json(&browser, "scrub", json!({ "preset": "devRefresh" }));
        assert_eq!(reply["origins"], 2);
        let asked: Vec<(u64, String)> = (fake.take_calls().into_iter())
            .filter_map(|call| match call {
                Call::DevTools {
                    id,
                    view: A,
                    method,
                    params,
                } => Some((id, format!("{method} {params}"))),
                _ => None,
            })
            .collect();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].1.contains("https://cdn.a.example") && asked[0].1.contains("indexeddb"));
        assert!(asked[1].1.contains("https://www.a.example") && !asked[1].1.contains("cookies"));
        // The page loads again, past the cache, once both are done; not before.
        let answer = |id: u64| EngineEvent::DevTools {
            id,
            result: Ok("{}".into()),
        };
        fake.script([answer(asked[0].0)]);
        fake.replay(&browser);
        assert!(!commands(&fake).contains(&Call::Nav(A, Nav::ReloadFresh)));
        fake.script([answer(asked[1].0)]);
        fake.replay(&browser);
        assert!(commands(&fake).contains(&Call::Nav(A, Nav::ReloadFresh)));
        // The exact origin only, the persona's cache, and the site's cookies: those are listed,
        // then each of the site's is deleted, its parent domain's too, and only then the page
        // loads again.
        rpc(
            &browser,
            "scrub",
            json!({ "what": { "storage": true, "cookies": true, "cache": true }, "scope": "origin" }),
        );
        let devtools = |fake: &FakeEngine| -> Vec<(u64, String)> {
            (fake.take_calls().into_iter())
                .filter_map(|call| match call {
                    Call::DevTools {
                        id, method, params, ..
                    } => Some((id, format!("{method} {params}"))),
                    _ => None,
                })
                .collect()
        };
        let sent = devtools(&fake);
        assert_eq!(sent.len(), 3);
        assert!(sent[0].1.contains("https://www.a.example") && !sent[0].1.contains("cookies"));
        assert_eq!(sent[1].1, "Network.clearBrowserCache {}");
        assert_eq!(sent[2].1, "Storage.getCookies {}");
        let listed = r#"{"cookies": [
            {"name": "s", "domain": ".a.example", "path": "/"},
            {"name": "t", "domain": "other.example", "path": "/"}
        ]}"#;
        fake.script([
            answer(sent[0].0),
            answer(sent[1].0),
            EngineEvent::DevTools {
                id: sent[2].0,
                result: Ok(listed.into()),
            },
        ]);
        fake.replay(&browser);
        let deletes = devtools(&fake);
        assert_eq!(
            deletes.iter().map(|d| d.1.as_str()).collect::<Vec<_>>(),
            [r#"Network.deleteCookies {"domain":".a.example","name":"s","path":"/"}"#]
        );
        assert!(!commands(&fake).contains(&Call::Nav(A, Nav::ReloadFresh)));
        fake.script([answer(deletes[0].0)]);
        fake.replay(&browser);
        assert!(commands(&fake).contains(&Call::Nav(A, Nav::ReloadFresh)));
        // The panel's size: every origin's usage, added up.
        rpc(&browser, "scrubPanel", json!({}));
        let sizes: Vec<u64> = (fake.take_calls().into_iter())
            .filter_map(|call| match call {
                Call::DevTools { id, method, .. } if method == "Storage.getUsageAndQuota" => {
                    Some(id)
                }
                _ => None,
            })
            .collect();
        assert_eq!(sizes.len(), 2);
        fake.script(sizes.iter().map(|&id| EngineEvent::DevTools {
            id,
            result: Ok(r#"{"usage": 1000, "quota": 9}"#.into()),
        }));
        fake.replay(&browser);
        assert!(pushed(&fake).contains(&json!({ "type": "scrubSizes", "storage": 2000 })));
        // Nothing to scrub on a page that is not a site.
        fake.script([EngineEvent::AddressChanged {
            view: A,
            url: "renegade://newtab/".into(),
        }]);
        fake.replay(&browser);
        let reply = rpc_json(&browser, "scrub", json!({ "preset": "signOut" }));
        assert!(reply["error"].is_string());
    }

    #[test]
    fn bookmarks_imported_once_and_no_history_while_it_is_off() {
        let db = TempDb::new("import");
        let dir = db.0.join("Chrome");
        std::fs::create_dir_all(&dir).unwrap();
        let marks = json!({ "roots": { "bookmark_bar": { "type": "folder", "name": "Bar", "children": [
            { "type": "url", "name": "Docs", "url": "https://docs.example/" }
        ]}}});
        std::fs::write(dir.join("Bookmarks"), marks.to_string()).unwrap();
        let source = import::Source {
            id: "chrome:Default".into(),
            name: "Google Chrome".into(),
            browser: "Google Chrome".into(),
            firefox: false,
            dir,
        };
        let fake = FakeEngine::new();
        let start = Start {
            history_off: true,
            ..with_urls(&["https://a.example/"])
        };
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let marks_and_history = |kind: &str| matches!(kind, "bookmarks" | "history");
        let import = || {
            let mut state = browser.state.lock().unwrap();
            state.import_from(&source, marks_and_history, "p")
        };
        // The history is off: none is read (there is none in this profile, which would fail).
        let shown = json!({ "name": "Google Chrome", "bookmarks": 1, "notes": [] });
        assert_eq!(import(), shown);
        // Again: what is bookmarked already is not added twice.
        let shown = json!({ "name": "Google Chrome", "bookmarks": 0, "notes": [] });
        assert_eq!(import(), shown);
        browser.flush();
        let kept = db.store().bookmarks().unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(
            (kept[0].url.as_str(), kept[0].folder.as_str()),
            ("https://docs.example/", "Bar")
        );
        // A profile that cannot be read says why.
        let gone = import::Source {
            dir: db.0.join("nowhere"),
            ..source.clone()
        };
        let everything = |_: &str| true;
        let reply = browser
            .state
            .lock()
            .unwrap()
            .import_from(&gone, everything, "p");
        let notes = reply["notes"].as_array().unwrap();
        let said: Vec<&str> = notes.iter().map(|n| n.as_str().unwrap()).collect();
        assert!(
            said.iter()
                .any(|n| n.starts_with("Open tabs: it has no open tabs saved"))
        );
        assert!(
            said.iter()
                .any(|n| n.starts_with("Bookmarks: could not read"))
        );
        assert!(
            said.iter()
                .any(|n| n.starts_with("Sign-ins: could not read"))
        );
        assert!(said.iter().any(|n| n.contains("chrome://password-manager")));
        assert!((fake.take_calls().iter()).all(|c| !matches!(c, Call::SetCookies(..))));
    }

    #[test]
    fn tabs_become_saved_sessions_and_sign_ins_go_to_the_persona_picked() {
        let db = TempDb::new("import-tabs");
        let dir = db.0.join("Firefox");
        std::fs::create_dir_all(dir.join("sessionstore-backups")).unwrap();
        let session = json!({ "windows": [
            { "tabs": [{ "entries": [{ "url": "https://a.example/", "title": "A" }], "index": 1, "pinned": true }] },
            { "tabs": [{ "entries": [{ "url": "https://b.example/", "title": "B" }], "index": 1 }] }
        ]})
        .to_string();
        // An LZ4 block of literals only.
        let mut file = b"mozLz40\0".to_vec();
        file.extend((session.len() as u32).to_le_bytes());
        file.push(0xf0);
        let mut n = session.len() - 15;
        while n >= 255 {
            file.push(255);
            n -= 255;
        }
        file.push(n as u8);
        file.extend(session.as_bytes());
        std::fs::write(dir.join("sessionstore-backups/recovery.jsonlz4"), file).unwrap();
        let cookies = rusqlite::Connection::open(dir.join("cookies.sqlite")).unwrap();
        cookies
            .execute_batch(
                "CREATE TABLE moz_cookies (originAttributes TEXT, name TEXT, value TEXT,
                     host TEXT, path TEXT, expiry INTEGER, isSecure INTEGER,
                     isHttpOnly INTEGER, sameSite INTEGER);
                 INSERT INTO moz_cookies VALUES ('', 'sid', 'x', '.a.example', '/',
                     99999999999, 1, 1, 1);",
            )
            .unwrap();
        drop(cookies);
        let source = import::Source {
            id: "firefox:x".into(),
            name: "Firefox".into(),
            browser: "Firefox".into(),
            firefox: true,
            dir,
        };
        let fake = FakeEngine::new();
        let writer = db.store().into_writer();
        let start = with_urls(&["https://a.example/"]);
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let mut state = browser.state.lock().unwrap();
        // Not a persona, and none kept yet: the first tab's.
        let first = state.import_persona("nobody");
        assert_eq!(first, state.tabs[0].persona);
        let wanted = |kind: &str| matches!(kind, "tabs" | "cookies");
        let reply = state.import_from(&source, wanted, &first);
        assert_eq!(
            (reply["tabs"].as_u64(), reply["cookies"].as_u64()),
            (Some(2), Some(1))
        );
        let names: Vec<&str> = state.sessions.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Tabs from Firefox, window 1", "Tabs from Firefox, window 2"]
        );
        let tab = &state.sessions[0].tabs[0];
        assert_eq!((tab.url.as_str(), tab.pinned), ("https://a.example/", true));
        assert_eq!(tab.persona, first);
        // Run again (D161): the same windows are not kept twice.
        state.import_from(&source, |kind| kind == "tabs", &first);
        assert_eq!(state.sessions.len(), 2);
        drop(state);
        assert!(fake.take_calls().contains(&Call::SetCookies(first, 1)));
    }

    #[test]
    fn only_exact_copies_of_an_import_are_repeats() {
        let session = |id, name: &str, urls: &[&str]| NamedSession {
            id,
            name: name.into(),
            created: id,
            tabs: (urls.iter())
                .map(|u| SavedTab {
                    url: (*u).into(),
                    persona: "p".into(),
                    ..SavedTab::default()
                })
                .collect(),
            summary: String::new(),
        };
        let sessions = [
            session(1, "Tabs from Chrome", &["a", "b"]),
            session(2, "Tabs from Edge", &["a", "b"]),
            session(3, "Tabs from Chrome", &["a", "b"]),
            session(4, "Tabs from Chrome", &["a"]),
            session(5, "Work", &["a"]),
            session(6, "Work", &["a"]),
            session(7, "Tabs from Chrome", &["a", "b"]),
        ];
        assert_eq!(repeated_imports(&sessions), [3, 7]);
    }

    #[test]
    fn a_page_bookmarked_is_kept_found_by_the_address_bar_and_deleted() {
        let db = TempDb::new("bookmark");
        let fake = FakeEngine::new();
        let start = with_urls(&["https://a.example/guide"]);
        let writer = db.store().into_writer();
        let browser = Browser::new(fake.clone(), engines(), writer, start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        assert_eq!(rpc_json(&browser, "ready", json!({}))["bookmarked"], false);
        assert_eq!(shortcut(ctrl(VK_D)), Some(Command::Bookmark));
        // The star (Ctrl+D): bookmarked, and kept.
        rpc(&browser, "bookmark", json!({}));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["bookmarked"], true);
        browser.flush();
        let kept = db.store().bookmarks().unwrap();
        assert_eq!(kept[0].url, "https://a.example/guide");
        // The address bar finds it by a word of its address.
        let found = rpc_json(
            &browser,
            "suggest",
            json!({ "text": "guide", "anchor": {} }),
        );
        let rows = found["rows"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|r| r["kind"] == "bookmark" && r["url"] == "https://a.example/guide")
        );
        // Settings lists it and deletes it; so does the star, the second time.
        let settings = |command: &str, body: Value| -> Value {
            let page = "renegade://settings/";
            let reply = browser.on_page_request(settings_request(command, body, page, true));
            serde_json::from_slice(&reply.body).unwrap()
        };
        let listed = settings("bookmarks", json!({}));
        let id = listed["bookmarks"][0]["id"].clone();
        assert_eq!(settings("deleteBookmark", json!({ "id": id }))["ok"], true);
        assert_eq!(rpc_json(&browser, "ready", json!({}))["bookmarked"], false);
        rpc(&browser, "bookmark", json!({}));
        rpc(&browser, "bookmark", json!({}));
        browser.flush();
        assert!(db.store().bookmarks().unwrap().is_empty());
        // Not a web page: nothing to bookmark.
        fake.script([EngineEvent::AddressChanged {
            view: A,
            url: "renegade://newtab/".into(),
        }]);
        fake.replay(&browser);
        rpc(&browser, "bookmark", json!({}));
        browser.flush();
        assert!(db.store().bookmarks().unwrap().is_empty());
    }

    #[test]
    fn the_storage_manager_measures_each_site_of_a_persona_and_clears_a_selection() {
        let fake = FakeEngine::new();
        let start = with_urls(&["https://www.a.example/page"]);
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let settings = |command: &str, body: Value| -> Value {
            let page = "renegade://settings/";
            let reply = browser.on_page_request(settings_request(command, body, page, true));
            serde_json::from_slice(&reply.body).unwrap()
        };
        let devtools = |fake: &FakeEngine| -> Vec<(u64, String)> {
            (fake.take_calls().into_iter())
                .filter_map(|call| match call {
                    Call::DevTools {
                        id, method, params, ..
                    } => Some((id, format!("{method} {params}"))),
                    _ => None,
                })
                .collect()
        };
        fake.take_calls();
        settings("storageScan", json!({}));
        // The open tab's site is measured, and the persona's cookies listed.
        let asked = devtools(&fake);
        assert_eq!(asked.len(), 2);
        assert!(
            asked[0].1.starts_with("Storage.getUsageAndQuota")
                && asked[0].1.contains("www.a.example")
        );
        assert_eq!(asked[1].1, "Storage.getCookies {}");
        assert_eq!(settings("storageSites", json!({}))["measuring"], true);
        let cookies = r#"{"cookies": [{"name": "s", "domain": ".b.example", "path": "/"}]}"#;
        fake.script([
            EngineEvent::DevTools {
                id: asked[0].0,
                result: Ok(r#"{"usage": 3000}"#.into()),
            },
            EngineEvent::DevTools {
                id: asked[1].0,
                result: Ok(cookies.into()),
            },
        ]);
        fake.replay(&browser);
        // A site only the cookies tell of is measured too.
        let more = devtools(&fake);
        assert_eq!(more.len(), 1);
        assert!(more[0].1.contains("https://b.example"));
        fake.script([EngineEvent::DevTools {
            id: more[0].0,
            result: Ok(r#"{"usage": 0}"#.into()),
        }]);
        fake.replay(&browser);
        let sites = settings("storageSites", json!({}));
        assert_eq!(sites["measuring"], false);
        let rows = sites["rows"].as_array().unwrap();
        let shown: Vec<(&str, u64, u64)> = (rows.iter())
            .map(|r| {
                (
                    r["site"].as_str().unwrap(),
                    r["bytes"].as_u64().unwrap(),
                    r["cookies"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(shown, [("a.example", 3000, 0), ("b.example", 0, 1)]);
        // Cleared: storage and service workers per origin, then the site's cookies; the row goes.
        let persona = rows[0]["persona"].clone();
        let reply = settings(
            "storageClear",
            json!({ "items": [{ "persona": persona, "site": "a.example" }] }),
        );
        assert_eq!(reply["cleared"], 1);
        let cleared = devtools(&fake);
        assert!(
            cleared[0].1.starts_with("Storage.clearDataForOrigin")
                && cleared[0].1.contains("service_workers")
        );
        assert_eq!(cleared.last().unwrap().1, "Storage.getCookies {}");
        let rows = settings("storageSites", json!({}))["rows"].clone();
        assert_eq!(rows.as_array().unwrap().len(), 1);
    }

    #[test]
    fn scrub_rules_presets_and_all_personas() {
        let identity = renegade_personas::IdentityPack::from_json(include_str!(
            "../../../packs/identity/characters.json"
        ))
        .unwrap();
        let first = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let work =
            Persona::new(&identity, Some("Work"), false, std::slice::from_ref(&first)).unwrap();
        let solo = Persona::new(
            &identity,
            Some("Solo"),
            false,
            &[first.clone(), work.clone()],
        )
        .unwrap();
        let (me, at_work) = (first.id.clone(), work.id.clone());
        let saved = |url: &str, persona: &str| SavedTab {
            url: url.into(),
            title: String::new(),
            persona: persona.into(),
            ..SavedTab::default()
        };
        let db = TempDb::new("scrub-rules");
        let fake = FakeEngine::new();
        let start = Start {
            session: vec![Session {
                window: None,
                tabs: vec![
                    saved("https://www.a.example/1", &me),
                    saved("https://www.a.example/2", &me),
                    saved("https://b.example/", &me),
                    saved("https://www.a.example/", &at_work),
                ],
                active: 0,
                ..Session::default()
            }],
            personas: vec![first, work, solo],
            ..Start::default()
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        let state = rpc_json(&browser, "ready", json!({}));
        let view = |i: usize| ViewId(state["tabs"][i]["id"].as_u64().unwrap());
        let devtools = |fake: &FakeEngine| -> Vec<(ViewId, String)> {
            (fake.take_calls().into_iter())
                .filter_map(|call| match call {
                    Call::DevTools {
                        view,
                        method,
                        params,
                        ..
                    } => Some((view, format!("{method} {params}"))),
                    _ => None,
                })
                .collect()
        };
        fake.take_calls();
        // Never cache, and sign out when the site's last tab closes: the site's tabs, in every
        // persona, run with the cache disabled; the other site's do not.
        let rule = json!({ "onClose": "signOut", "neverCache": true });
        rpc(
            &browser,
            "scrubRule",
            json!({ "site": "a.example", "rule": rule }),
        );
        let off = r#"Network.setCacheDisabled {"cacheDisabled":true}"#;
        let sent = devtools(&fake);
        assert_eq!(
            sent,
            [
                (view(0), off.into()),
                (view(1), off.into()),
                (view(3), off.into())
            ]
        );
        // A preset saved, and made the site's button: storage only, no cookies.
        let wipe = json!({ "name": "Wipe", "what": { "storage": true } });
        assert_eq!(
            rpc_json(&browser, "savePreset", wipe),
            json!({ "ok": true })
        );
        let taken = json!({ "name": "devRefresh", "what": {} });
        assert!(rpc_json(&browser, "savePreset", taken)["error"].is_string());
        let rule = json!({ "default": "Wipe", "onClose": "signOut", "neverCache": true });
        rpc(
            &browser,
            "scrubRule",
            json!({ "site": "a.example", "rule": rule }),
        );
        rpc(&browser, "scrub", json!({ "preset": "button" }));
        let sent = devtools(&fake);
        assert!(!sent.is_empty());
        assert!(sent.iter().all(|(v, c)| *v == view(0)
            && c.contains("local_storage")
            && !c.contains("service_workers")));
        browser.flush();
        let kept = db.store().get(SCRUB_RULES).unwrap().unwrap();
        assert!(kept.contains("Wipe") && kept.contains("a.example"));
        // All personas: work's tab clears it too; Solo has no tab open, and is named.
        let reply = rpc_json(
            &browser,
            "scrub",
            json!({ "what": { "cookies": true }, "where": "all" }),
        );
        assert_eq!(reply["skipped"], json!(["Solo"]));
        let listed: Vec<ViewId> = (devtools(&fake).into_iter())
            .filter(|(_, c)| c.starts_with("Storage.getCookies"))
            .map(|(v, _)| v)
            .collect();
        assert_eq!(listed.len(), 2);
        assert!(listed.contains(&view(0)) && listed.contains(&view(3)));
        // The site's first tab in Me closes: another is open there, nothing runs. The second
        // closes: Me's cookies are listed for the site's, through Me's other tab.
        let close = |v: ViewId| {
            fake.script([EngineEvent::ViewClosed {
                view: v,
                with_window: false,
            }]);
            fake.replay(&browser);
        };
        close(view(0));
        assert!(
            !devtools(&fake)
                .iter()
                .any(|(_, c)| c.starts_with("Storage.getCookies"))
        );
        close(view(1));
        let sent = devtools(&fake);
        assert!(sent.contains(&(view(2), "Storage.getCookies {}".into())));
    }

    #[test]
    fn an_ad_reported_hints_with_ai_off_and_offers_forge_with_ai_on() {
        let browser_with = |mode: &str| {
            let dir = TempDb::new("hint-reports");
            let keystore = Box::new(renegade_vault::MemoryKeystore::default());
            let config =
                json!({ "mode": mode, "base": "http://127.0.0.1:9/", "roles": { "think": "t" } });
            let ai = crate::ai::Ai::new(
                &config.to_string(),
                Default::default(),
                PathBuf::new(),
                keystore,
            );
            let start = Start {
                ai,
                reports: dir.0.join("reports"),
                ..with_urls(&["https://www.news.example/story"])
            };
            let fake = FakeEngine::new();
            let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
            fake.script([EngineEvent::Ready]);
            fake.replay(&browser);
            rpc(&browser, "ready", json!({}));
            (browser, dir)
        };
        let report = |browser: &Browser<FakeEngine>| {
            rpc(browser, "report", json!({ "kind": "ad", "note": "" }));
            rpc_json(browser, "ready", json!({}))["hint"].clone()
        };

        // AI on: Forge's offer (D107), each time; its answer starts Forge on the tab.
        let (browser, _dir) = browser_with("local");
        for _ in 0..2 {
            let offer = report(&browser);
            assert_eq!(
                (&offer["id"], &offer["forge"]),
                (&json!("ads"), &json!(true))
            );
            rpc(&browser, "hint", json!({ "answer": "never" }));
        }
        report(&browser);
        assert_eq!(
            rpc_json(&browser, "hint", json!({ "answer": "fix" }))["ok"],
            true
        );
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(
            (&state["hint"], &state["forge"]["busy"]),
            (&Value::Null, &json!(true))
        );

        // AI off: the hint, once.
        let (browser, _dir) = browser_with("off");
        assert_eq!(report(&browser)["id"], "ads");
        rpc(&browser, "hint", json!({ "answer": "never" }));
        assert_eq!(rpc_json(&browser, "ready", json!({}))["hint"], Value::Null);
        let state = browser.state.lock().unwrap();
        assert!(state.ai.config().dismissed.contains("ads"));
        drop(state);
        assert_eq!(report(&browser), Value::Null);
    }

    #[test]
    fn a_report_keeps_the_pages_requests_note_and_html() {
        let dir = TempDb::new("reports");
        let fake = FakeEngine::new();
        let start = Start {
            reports: dir.0.join("reports"),
            ..with_urls(&["https://www.news.example/story", "renegade://newtab/"])
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([
            EngineEvent::Ready,
            requests(
                A,
                &[
                    ("https://www.news.example/app.js", Verdict::Allow),
                    ("https://ads.example/a.js", Verdict::Block),
                ],
            ),
        ]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        fake.take_calls();

        let report = |body: Value| {
            serde_json::from_slice::<Value>(&rpc(&browser, "report", body).body).unwrap()
        };
        let reply = report(json!({ "kind": "ad", "note": "a banner over the story" }));
        let folder = std::path::PathBuf::from(reply["folder"].as_str().unwrap());
        assert!(folder.starts_with(dir.0.join("reports")));
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(folder.join("report.json")).unwrap())
                .unwrap();
        assert_eq!(saved["kind"], "ad");
        assert_eq!(saved["note"], "a banner over the story");
        assert_eq!(saved["url"], "https://www.news.example/story");
        assert_eq!(saved["lists"], json!([]));
        assert_eq!(saved["requests"].as_array().unwrap().len(), 2);
        assert_eq!(
            saved["requests"][1],
            json!({
                "url": "https://ads.example/a.js",
                "method": "GET",
                "source": "https://www.news.example",
                "type": "script",
                "verdict": "block",
            })
        );

        // The page's HTML follows, when the engine has read it. (The shell is told of the
        // hint the report brought, D106.)
        let id = match fake.take_calls().as_slice() {
            [Call::PageSource { id, view }, ..] if *view == A => *id,
            calls => panic!("{calls:?}"),
        };
        fake.script([EngineEvent::PageSource {
            id,
            html: Some("<html><body>story</body></html>".into()),
        }]);
        fake.replay(&browser);
        assert_eq!(
            std::fs::read_to_string(folder.join("page.html")).unwrap(),
            "<html><body>story</body></html>"
        );

        // Only "ad" or "broken", and only for a web page.
        assert!(report(json!({ "kind": "other" }))["error"].is_string());
        rpc(&browser, "select", json!({ "id": B.0 }));
        assert!(report(json!({ "kind": "broken" }))["error"].is_string());
    }

    #[test]
    fn shield_counts_what_it_blocked_on_each_page() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        fake.script([
            EngineEvent::AddressChanged {
                view: A,
                url: "https://www.news.example/story".into(),
            },
            requests(
                A,
                &[
                    ("https://ads.example/a.js", Verdict::Block),
                    ("https://www.news.example/app.js", Verdict::Allow),
                    ("https://ads.example/a2.js", Verdict::Block),
                ],
            ),
            requests(A, &[("https://ads.example/b.js", Verdict::Block)]),
            requests(B, &[("https://ads.example/c.js", Verdict::Block)]),
        ]);
        fake.replay(&browser);
        let state = last_state(&fake);
        assert_eq!(state["tabs"][0]["blocked"], 3);
        assert_eq!(state["tabs"][1]["blocked"], 1);
        assert_eq!(
            state["shield"],
            json!({ "site": "news.example", "paused": false, "pagePaused": false })
        );
        // A new page in the tab starts with a clean ledger; the other tab keeps its own.
        fake.script([EngineEvent::PageStarted { view: A }]);
        fake.replay(&browser);
        let state = last_state(&fake);
        assert_eq!(state["tabs"][0]["blocked"], 0);
        assert_eq!(state["tabs"][1]["blocked"], 1);
    }

    #[test]
    fn the_new_tab_page_counts_shield_opens_personas_and_answers_only_itself() {
        let db = TempDb::new("newtab");
        let fake = FakeEngine::new();
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let me = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let start = Start {
            shield_blocked: "40 2026-01-01 7".into(),
            personas: vec![me.clone()],
            ..with_urls(&["https://www.news.example/story"])
        };
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        fake.script([requests(
            A,
            &[
                ("https://ads.example/a.js", Verdict::Block),
                ("https://www.news.example/app.js", Verdict::Allow),
                ("https://ads.example/b.js", Verdict::Block),
            ],
        )]);
        fake.replay(&browser);
        let ask = |command: &str, body: Value, frame: &str| {
            let request = PageRequest {
                url: format!("renegade://newtab/rpc/{command}"),
                frame_url: frame.into(),
                ..settings_request(command, body, frame, true)
            };
            browser.on_page_request(request)
        };
        let get = ask("get", json!({}), "renegade://newtab/");
        let got: Value = serde_json::from_slice(&get.body).unwrap();
        // An earlier day's count is not today's; the total goes on.
        assert_eq!(got["shield"], json!({ "today": 2, "total": 42 }));
        assert_eq!(got["personas"][0]["label"], "Me");
        assert_eq!(got["littleHistory"], true);
        // Only the page itself: not Settings, not a web page.
        assert_eq!(ask("get", json!({}), "renegade://settings/").status, 403);
        assert_eq!(ask("get", json!({}), "https://evil.example/").status, 403);
        // A persona's chip opens a new tab in it; a burner is never asked for by id.
        fake.take_calls();
        ask("newTab", json!({ "persona": me.id }), "renegade://newtab/");
        assert!(
            fake.take_calls().iter().any(
                |c| matches!(c, Call::CreateView { opts, .. } if opts.url == pages::NEW_TAB_URL)
            )
        );
        let refused = ask(
            "newTab",
            json!({ "persona": "nobody" }),
            "renegade://newtab/",
        );
        let refused: Value = serde_json::from_slice(&refused.body).unwrap();
        assert!(refused["error"].is_string());
        // The counts are kept at the next page start.
        fake.script([EngineEvent::PageStarted { view: A }]);
        fake.replay(&browser);
        browser.flush();
        let kept = db.store().get(SHIELD_BLOCKED).unwrap().unwrap_or_default();
        assert!(kept.starts_with("42 ") && kept.ends_with(" 2"), "{kept}");
    }

    #[test]
    fn the_shield_button_pauses_and_resumes_a_site_and_reloads_the_page() {
        let db = TempDb::new("pause");
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            with_urls(&["https://shop.example.co.uk/basket", "renegade://newtab/"]),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        let reply = rpc(&browser, "pauseShield", json!({ "paused": true }));
        assert_eq!(reply.status, 200);
        let calls = fake.take_calls();
        assert!(calls.contains(&Call::Nav(A, Nav::ReloadFresh)));
        assert!(calls.contains(&Call::Focus(A)));
        assert!(browser.shield.is_paused("example.co.uk"));
        // Every renderer hears of the pause before the reload, so the page's scriptlets stop.
        let told = calls
            .iter()
            .position(|c| *c == Call::PageState(browser.shield.page_state()));
        let reloaded = calls
            .iter()
            .position(|c| *c == Call::Nav(A, Nav::ReloadFresh));
        assert!(told.is_some() && told < reloaded);
        browser.flush();
        assert_eq!(db.store().paused_sites().unwrap(), ["example.co.uk"]);
        rpc(&browser, "pauseShield", json!({ "paused": false }));
        assert_eq!(browser.shield.page_state(), "");
        let state = last_state(&fake);
        assert_eq!(state["shield"]["paused"], false);
        assert!(!browser.shield.is_paused("example.co.uk"));
        // A page that is not a web site has no Shield button, and cannot be paused.
        rpc(&browser, "select", json!({ "id": B.0 }));
        assert_eq!(last_state(&fake)["shield"], Value::Null);
        let refused: Value =
            serde_json::from_slice(&rpc(&browser, "pauseShield", json!({ "paused": true })).body)
                .unwrap();
        assert!(refused["error"].is_string());
        assert!(!fake.take_calls().iter().any(|c| matches!(c, Call::Nav(..))));
    }

    #[test]
    fn what_the_body_filter_took_out_is_in_the_ledger() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        let filtered = |kind: ResourceKind, rule: &str, n: u32| EngineEvent::BodyFiltered {
            view: A,
            request: Request {
                url: "https://a.example/".into(),
                kind,
                ..Request::default()
            },
            ledger: vec![(rule.to_owned(), n)],
        };
        fake.script([
            filtered(
                ResourceKind::MainFrame,
                "html filter: script:has-text(ad)",
                2,
            ),
            filtered(ResourceKind::Xhr, "pruned: adSlots", 1),
            filtered(ResourceKind::Xhr, "pruned: adSlots", 1),
        ]);
        fake.replay(&browser);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        let hidden = panel["hidden"].as_array().unwrap();
        assert!(
            hidden.contains(&json!({ "rule": "html filter: script:has-text(ad)", "count": 2 }))
        );
        assert!(hidden.contains(&json!({ "rule": "pruned: adSlots", "count": 2 })));
        // The document's own entry stays when its page starts after it; the rest goes, and a
        // page at another address starts with nothing.
        let at = |url: &str| EngineEvent::AddressChanged {
            view: A,
            url: url.into(),
        };
        fake.script([
            at("https://a.example/#top"),
            EngineEvent::PageStarted { view: A },
        ]);
        fake.replay(&browser);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        assert_eq!(
            panel["hidden"],
            json!([{ "rule": "html filter: script:has-text(ad)", "count": 2 }])
        );
        fake.script([
            at("https://b.example/"),
            EngineEvent::PageStarted { view: A },
        ]);
        fake.replay(&browser);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        assert_eq!(panel["hidden"], json!([]));
    }

    #[test]
    fn a_cleaned_address_is_listed_but_not_counted_as_blocked() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        let cleaned = Verdict::Rewrite(renegade_engine::Rewrite {
            url: Some("https://shop.example/item".into()),
            ..Default::default()
        });
        let trimmed = Verdict::Rewrite(renegade_engine::Rewrite {
            referrer: Some("https://www.news.example/".into()),
            ..Default::default()
        });
        fake.script([
            EngineEvent::AddressChanged {
                view: A,
                url: "https://www.news.example/story".into(),
            },
            requests(
                A,
                &[
                    ("https://shop.example/item?utm_source=x", cleaned),
                    ("https://cdn.example/lib.js", trimmed),
                    ("https://ads.example/a.js", Verdict::Block),
                ],
            ),
        ]);
        fake.replay(&browser);
        assert_eq!(last_state(&fake)["tabs"][0]["blocked"], 1);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        assert_eq!(
            panel["requests"],
            json!([
                { "host": "ads.example", "what": "blocked", "count": 1 },
                { "host": "shop.example", "what": "cleaned", "count": 1 },
            ])
        );
    }

    #[test]
    fn the_panel_pauses_one_page_until_renegade_closes() {
        let db = TempDb::new("pause-page");
        let fake = FakeEngine::new();
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            with_urls(&["https://shop.example.co.uk/basket#top"]),
            no_lists(),
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        rpc(
            &browser,
            "pauseShield",
            json!({ "scope": "page", "paused": true }),
        );
        let state = last_state(&fake);
        assert!(
            browser
                .shield
                .is_paused_on("https://shop.example.co.uk/basket")
        );
        assert!(!browser.shield.is_paused_on("https://shop.example.co.uk/"));
        assert_eq!(state["shield"]["pagePaused"], true);
        assert_eq!(state["shield"]["paused"], false);
        // Not saved: the site's pauses are.
        browser.flush();
        assert!(db.store().paused_sites().unwrap().is_empty());
        rpc(
            &browser,
            "pauseShield",
            json!({ "scope": "page", "paused": false }),
        );
        assert_eq!(last_state(&fake)["shield"]["pagePaused"], false);
    }

    fn frame(id: &str, url: &str) -> Frame {
        Frame {
            id: id.into(),
            url: url.into(),
            main: id == "main",
            page: "https://www.news.example/story".into(),
        }
    }

    #[test]
    fn the_page_agent_is_answered_and_what_it_hid_goes_in_the_ledger() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        let main = frame("main", "https://www.news.example/story");
        let ad = frame("ad", "https://ads.example/frame");
        let answer = browser.on_agent_message(A, &main, r#"{"t":"start"}"#);
        assert_eq!(
            serde_json::from_str::<Value>(&answer.unwrap()).unwrap(),
            json!({ "hide": [], "procedural": [], "generic": true, "consent": true, "steps": [], "verify": true, "probes": [], "guard": null, "sponsorblock": null })
        );
        let hid = |frame: &Frame, message: Value| {
            let answer = browser.on_agent_message(A, frame, &message.to_string());
            assert_eq!(answer, None);
        };
        hid(
            &main,
            json!({ "t": "hidden", "elements": 3, "rules": [[".ad", 2], ["#top-ad", 1]] }),
        );
        hid(
            &ad,
            json!({ "t": "hidden", "elements": 1, "frames": 1, "rules": [[".ad", 1]] }),
        );
        assert_eq!(last_state(&fake)["tabs"][0]["hidden"], 4);
        // A frame's newer survey replaces its older one.
        hid(
            &main,
            json!({ "t": "hidden", "elements": 2, "rules": [[".ad", 2]] }),
        );
        assert_eq!(last_state(&fake)["tabs"][0]["hidden"], 3);
        fake.script([
            EngineEvent::AddressChanged {
                view: A,
                url: "https://www.news.example/story".into(),
            },
            requests(
                A,
                &[
                    ("https://ads.example/a.js", Verdict::Block),
                    ("https://www.news.example/app.js", Verdict::Allow),
                    ("https://ads.example/b.js", Verdict::Block),
                    (
                        "https://cdn.example/stub.js",
                        Verdict::Redirect(Default::default()),
                    ),
                ],
            ),
        ]);
        fake.replay(&browser);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        assert_eq!(
            panel,
            json!({
                "requests": [
                    { "host": "ads.example", "what": "blocked", "count": 2 },
                    { "host": "cdn.example", "what": "standIn", "count": 1 },
                ],
                "notKept": 0,
                "hidden": [{ "rule": ".ad", "count": 3 }],
                "framesStopped": 1,
                "consent": [],
            })
        );
        // Cookie Monster's word on the banner goes in the panel; a later word replaces it.
        let banner = |outcome: &str| {
            let message = json!({ "t": "consent", "cmp": "Didomi", "outcome": outcome });
            browser.on_agent_message(A, &main, &message.to_string())
        };
        assert_eq!(banner("refused"), None);
        assert_eq!(banner("checked"), None);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        assert_eq!(
            panel["consent"],
            json!([{ "cmp": "Didomi", "outcome": "checked" }])
        );
        assert_eq!(banner("accepted"), None);
        // A new page starts with a clean ledger.
        fake.script([EngineEvent::PageStarted { view: A }]);
        fake.replay(&browser);
        assert_eq!(last_state(&fake)["tabs"][0]["hidden"], 0);
        // An agent in a tab the app does not know is ignored.
        hid(&main, json!({ "t": "hidden", "elements": 2, "rules": [] }));
        assert_eq!(
            browser.on_agent_message(ViewId(99), &main, r#"{"t":"hidden","elements":5}"#),
            None
        );
        assert_eq!(last_state(&fake)["tabs"][0]["hidden"], 2);
    }

    #[test]
    fn sponsorblock_looks_up_a_hash_prefix_and_its_skips_go_in_the_ledger() {
        let db = TempDb::new("sponsorblock");
        let fake = FakeEngine::new();
        let pack = include_str!("../../../packs/shield-core/sponsorblock.json");
        let lists = no_lists();
        lists
            .shield
            .set_sponsorblock(sponsorblock::pack(pack).unwrap());
        let start = with_urls(&["a"]);
        let browser = Browser::new(
            fake.clone(),
            engines(),
            db.store().into_writer(),
            start,
            lists,
        );
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        fake.take_calls();
        let url = "https://www.youtube.com/watch?v=rnGdTest001";
        let watch = Frame {
            id: "main".into(),
            url: url.into(),
            main: true,
            page: url.into(),
        };
        let said = |message: &Value| {
            let answer = browser.on_agent_message(A, &watch, &message.to_string());
            answer.map(|a| serde_json::from_str::<Value>(&a).unwrap())
        };
        let start = json!({ "t": "start" });
        assert_eq!(
            said(&start).unwrap()["sponsorblock"]["categories"][0]["id"],
            "sponsor"
        );
        // The first ask starts the lookup, by hash prefix only; the agent asks again.
        let ask = json!({ "t": "segments", "id": "rnGdTest001" });
        let wait = json!({ "sb": { "id": "rnGdTest001", "wait": true } });
        assert_eq!(said(&ask), Some(wait.clone()));
        let fetches: Vec<(u64, String)> = fake
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Fetch { id, url } => Some((id, url)),
                _ => None,
            })
            .collect();
        assert_eq!(fetches.len(), 1);
        let (id, lookup) = &fetches[0];
        assert!(lookup.starts_with("https://sponsor.ajay.app/api/skipSegments/5aae?categories="));
        assert!(!lookup.contains("rnGdTest001"));
        assert_eq!(said(&ask), Some(wait));
        assert!(fake.take_calls().is_empty());
        // The answer is SponsorBlock's, not a filter list's: the video's segments come out of it.
        let answer = include_bytes!("../../../tests/fixtures/sponsorblock/answer.json");
        fake.script([EngineEvent::Fetched {
            id: *id,
            result: Ok(answer.to_vec()),
        }]);
        fake.replay(&browser);
        assert_eq!(
            said(&ask).unwrap()["sb"]["segments"],
            json!([
                ["intro", 0.0, 4.5],
                ["sponsor", 62.25, 105.0],
                ["selfpromo", 300.0, 312.5]
            ])
        );
        // A skip goes in the page's ledger and counts.
        let skipped = json!({ "t": "skipped", "category": "sponsor", "start": 62.25, "end": 105 });
        assert_eq!(said(&skipped), None);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        assert_eq!(
            panel["hidden"],
            json!([{ "rule": "SponsorBlock: skipped Sponsor, 1:02 to 1:45", "count": 1 }])
        );
        assert_eq!(last_state(&fake)["tabs"][0]["hidden"], 1);
        // Undone, the line leaves the ledger and the count; a later skip comes back.
        let mut undone = skipped.clone();
        undone["undone"] = json!(true);
        assert_eq!(said(&undone), None);
        let panel: Value =
            serde_json::from_slice(&rpc(&browser, "shieldPanel", json!({})).body).unwrap();
        assert_eq!(panel["hidden"], json!([]));
        assert_eq!(last_state(&fake)["tabs"][0]["hidden"], 0);
        assert_eq!(said(&undone), None); // nothing left to take back: no change
        said(&skipped);
        assert_eq!(last_state(&fake)["tabs"][0]["hidden"], 1);
        // Settings › Shield: skip (the default), marked only, or off.
        let settings = |command: &str, body: Value| {
            let request = settings_request(command, body, "renegade://settings/", true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        assert_eq!(settings("get", json!({}))["sponsorblock"], "skip");
        assert_eq!(
            settings("setSponsorBlock", json!({ "mode": "mark" }))["ok"],
            true
        );
        assert_eq!(
            said(&start).unwrap()["sponsorblock"]["categories"][0]["skip"],
            false
        );
        assert!(settings("setSponsorBlock", json!({ "mode": "sometimes" }))["error"].is_string());
        assert_eq!(
            settings("setSponsorBlock", json!({ "mode": "off" }))["ok"],
            true
        );
        assert_eq!(said(&start).unwrap()["sponsorblock"], Value::Null);
        assert_eq!(said(&ask), None);
        browser.flush();
        assert_eq!(
            db.store().get(SPONSORBLOCK).unwrap().as_deref(),
            Some("off")
        );
    }

    #[test]
    fn video_times_read_as_players_show_them() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(62.25), "1:02");
        assert_eq!(clock(3605.0), "1:00:05");
    }

    /// The Settings page's site fixes: (id, origin, the recipe's JSON).
    fn site_fixes(browser: &Browser<FakeEngine>) -> Vec<(String, String, Value)> {
        let request = settings_request("get", json!({}), "renegade://settings/", true);
        let got: Value = serde_json::from_slice(&browser.on_page_request(request).body).unwrap();
        let recipes = got["recipes"].as_array().unwrap().iter();
        let recipes = recipes.map(|r| {
            let json = serde_json::from_str(r["json"].as_str().unwrap()).unwrap();
            (
                r["id"].as_str().unwrap().to_owned(),
                r["origin"].as_str().unwrap().to_owned(),
                json,
            )
        });
        recipes.collect()
    }

    fn panel_rules(browser: &Browser<FakeEngine>) -> Vec<String> {
        let panel: Value =
            serde_json::from_slice(&rpc(browser, "shieldPanel", json!({})).body).unwrap();
        let hidden = panel["hidden"].as_array().unwrap().iter();
        hidden
            .map(|h| h["rule"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn the_verifier_keeps_its_fixes_and_gives_a_page_the_stand_in_it_missed() {
        let (fake, browser) = started();
        let pack = include_str!("../../../packs/shield-core/stand-ins.json");
        browser
            .shield
            .set_stand_ins(renegade_shield::stand_ins(pack).unwrap());
        rpc(&browser, "ready", json!({}));
        let page = "https://www.news.example/story";
        let script = |url: &str| Request {
            url: url.into(),
            page: page.into(),
            source: page.into(),
            kind: ResourceKind::Script,
            ..Request::default()
        };
        fake.script([EngineEvent::Requests {
            view: A,
            requests: vec![
                (
                    script("https://www.google-analytics.com/analytics.js"),
                    Verdict::Block,
                ),
                (script("https://cdn.news.example/app.js"), Verdict::Allow),
            ],
        }]);
        fake.replay(&browser);
        let main = frame("main", page);
        let health = json!({
            "t": "health", "text": 4000,
            "fixes": [
                { "fix": "unhide", "rule": ".article-body", "kind": "list" },
                { "fix": "wall", "sel": "#adblock-wall" },
            ],
            "missing": ["ga"], "failed": [],
        });
        let answer = browser
            .on_agent_message(A, &main, &health.to_string())
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&answer).unwrap(),
            json!({ "standins": ["google-analytics_analytics.js"] })
        );
        let fixes = site_fixes(&browser);
        assert_eq!(fixes[0].0, "verifier:news.example:1");
        assert_eq!(
            fixes[0].2["filters"],
            json!([
                "news.example#@#.article-body",
                "||www.google-analytics.com/analytics.js^$script,redirect=google-analytics_analytics.js,domain=news.example",
            ])
        );
        assert_eq!(
            fixes[0].2["steps"],
            json!([{ "do": "hide", "sel": "#adblock-wall" }, { "do": "unlock-scroll" }])
        );
        let rules = panel_rules(&browser);
        assert!(rules.contains(&"verifier: hid an anti-adblock wall".to_owned()));
        assert!(
            rules
                .iter()
                .any(|r| r.starts_with("verifier: google-analytics_analytics.js stands in"))
        );
        // The same again changes nothing; a frame that is not the page's own is not heard.
        browser.on_agent_message(A, &main, &health.to_string());
        assert_eq!(site_fixes(&browser).len(), 1);
        assert_eq!(site_fixes(&browser)[0].0, "verifier:news.example:1");
        let ad = frame("ad", "https://ads.example/frame");
        assert_eq!(browser.on_agent_message(A, &ad, &health.to_string()), None);
    }

    /// Forge (layer 4): asked on a click, the model's answers go through `from_model` and a
    /// trial each; a refused answer and a recipe that broke the page are told to the next
    /// round, and the third round's recipe passes and is kept, with its fingerprint.
    #[test]
    fn reforge_rebuilds_a_page_and_the_second_time_needs_no_model() {
        let extractor = r#"{"reforge": {"layout": "article", "fields": {
            "title": {"sel": "h1"}, "body": {"sel": ".story"}}, "drop": [".promo"]}}"#;
        let answers = [
            r#"{"filters": ["news.example##.ad-rail"], "reforge": {"layout": "article", "fields": {"title": {"sel": "h1"}}}}"#,
            r#"{"reforge": {"layout": "article", "fields": {"title": {"sel": "h1"}, "body": {"sel": ".missing"}}}}"#,
            extractor,
        ];
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let heard = Arc::clone(&asked);
        let base = crate::ai::tests::serve(move |body| {
            let mut heard = heard.lock().unwrap();
            heard.push(body["messages"][1]["content"].as_str().unwrap().to_owned());
            let text = answers[(heard.len() - 1).min(2)];
            json!({ "choices": [{ "message": { "content": text } }] })
        });
        let config = json!({ "mode": "local", "base": base, "roles": { "think": "t" } });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let mut ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        ai.load_index(Vec::new());
        let url = "https://www.news.example/story";
        let start = Start {
            ai,
            ..with_urls(&[url])
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["forge"]["rebuild"],
            true
        );
        let html = "<body><div class=\"ad-rail\">Buy</div><h1>River news</h1>\
            <div class=\"story\"><p>The story.</p><p class=\"promo\">Subscribe</p>\
            <script>steal()</script></div></body>";
        // Asks for a rebuild, answers the page's HTML; the address the tab is sent to.
        let rebuild = || {
            fake.take_calls();
            assert_eq!(rpc_json(&browser, "reforge", json!({}))["ok"], true);
            let id = (fake.take_calls().into_iter())
                .find_map(|c| match c {
                    Call::PageSource { id, view } if view == A => Some(id),
                    _ => None,
                })
                .unwrap();
            fake.script([EngineEvent::PageSource {
                id,
                html: Some(html.into()),
            }]);
            fake.replay(&browser);
            let begun = Instant::now();
            loop {
                let shown = (fake.take_calls().into_iter()).find_map(|c| match c {
                    Call::Navigate(A, to) if to.starts_with("renegade://reforge/") => Some(to),
                    _ => None,
                });
                if let Some(shown) = shown {
                    return shown;
                }
                assert!(
                    begun.elapsed() < std::time::Duration::from_secs(5),
                    "not rebuilt: {}",
                    rpc_json(&browser, "ready", json!({}))["forge"]
                );
                fake.script([EngineEvent::Woken]);
                fake.replay(&browser);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let page = |to: &str| {
            browser.on_page_request(PageRequest {
                url: to.into(),
                method: "GET".into(),
                body: Vec::new(),
                from_shell: false,
                window: ViewId::default(),
                frame_url: String::new(),
                main_frame: true,
            })
        };
        let shown = rebuild();
        assert!(shown.ends_with("?from=https%3A%2F%2Fwww.news.example%2Fstory"));
        let answer = page(&shown);
        assert_eq!(answer.csp, Some(pages::REFORGE_CSP));
        let body = String::from_utf8(answer.body).unwrap();
        assert!(body.contains("<h1>River news</h1>") && body.contains("<p>The story.</p>"));
        assert!(!body.contains("Subscribe") && !body.contains("steal") && !body.contains("Buy"));
        let state = rpc_json(&browser, "ready", json!({}));
        assert!(
            state["forge"]["status"]
                .as_str()
                .unwrap()
                .starts_with("Rebuilt")
        );
        // The model's refusals and the failed extractor were told to the next rounds.
        assert_eq!(asked.lock().unwrap().len(), 3);
        assert!(asked.lock().unwrap()[1].contains("may have only `reforge`"));
        assert!(asked.lock().unwrap()[2].contains("nothing on the page matches `body`"));
        let fixes = site_fixes(&browser);
        let kept = fixes.iter().find(|f| f.1 == "forge").unwrap();
        assert_eq!(kept.2["reforge"]["fields"]["body"]["sel"], ".story");
        // The second time, the kept extractor rebuilds it: no model, a new address.
        let again = rebuild();
        assert_ne!(again, shown);
        assert_eq!(asked.lock().unwrap().len(), 3);
        // The earlier one stays for Back; one that is gone says so, with the original's link.
        assert!(
            String::from_utf8(page(&shown).body)
                .unwrap()
                .contains("River news")
        );
        let gone = page("renegade://reforge/00?from=https%3A%2F%2Fwww.news.example%2Fstory");
        let gone = String::from_utf8(gone.body).unwrap();
        assert!(
            gone.contains("is gone") && gone.contains("href=\"https://www.news.example/story\"")
        );
        // From the rebuilt page to `to`, loaded: the page source asked for, if it is.
        let follow = |to: &str| {
            fake.script([
                EngineEvent::AddressChanged {
                    view: A,
                    url: again.clone(),
                },
                EngineEvent::AddressChanged {
                    view: A,
                    url: to.into(),
                },
                EngineEvent::LoadingChanged {
                    view: A,
                    loading: false,
                    can_go_back: true,
                    can_go_forward: false,
                },
            ]);
            fake.take_calls();
            fake.replay(&browser);
            (fake.take_calls().into_iter()).find_map(|c| match c {
                Call::PageSource { id, view } if view == A => Some(id),
                _ => None,
            })
        };
        // "Show original" is not rebuilt, nor a link to a site without an extractor.
        assert_eq!(follow(url), None);
        assert_eq!(follow("https://other.example/"), None);
        // A link in it to another story opens rebuilt, by the extractor, without the model.
        let id = follow("https://www.news.example/next").unwrap();
        fake.script([EngineEvent::PageSource {
            id,
            html: Some(html.replace("River news", "Lake news")),
        }]);
        fake.replay(&browser);
        let next = (fake.take_calls().into_iter())
            .find_map(|c| match c {
                Call::Navigate(A, to) if to.starts_with("renegade://reforge/") => Some(to),
                _ => None,
            })
            .unwrap();
        assert!(
            String::from_utf8(page(&next).body)
                .unwrap()
                .contains("Lake news")
        );
        assert_eq!(asked.lock().unwrap().len(), 3);
        // The extractor's fingerprint: the fields it needs.
        let kept = site_fixes(&browser);
        let kept = kept.iter().find(|f| f.1 == "forge").unwrap();
        assert_eq!(kept.2["fingerprint"]["selectors"], json!(["h1", ".story"]));
        let forged = page("renegade://reforge/x?from=javascript%3Aalert(1)");
        assert!(
            !String::from_utf8(forged.body)
                .unwrap()
                .contains("javascript")
        );
    }

    /// A page whose content is for subscribers (schema.org `isAccessibleForFree` false) is not
    /// rebuilt and Forge writes no fix from it: the model is never asked (D179).
    #[test]
    fn a_restricted_page_is_never_rebuilt_or_fixed() {
        let asked = Arc::new(Mutex::new(0));
        let heard = Arc::clone(&asked);
        let base = crate::ai::tests::serve(move |_| {
            *heard.lock().unwrap() += 1;
            json!({ "choices": [{ "message": { "content": "{}" } }] })
        });
        let config = json!({ "mode": "local", "base": base, "roles": { "think": "t" } });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let mut ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        ai.load_index(Vec::new());
        let start = Start {
            ai,
            ..with_urls(&["https://www.news.example/story"])
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let html = r#"<script type="application/ld+json">{"@type": "NewsArticle",
            "isAccessibleForFree": false}</script><h1>River news</h1>
            <div class="story"><p>The whole story, sent with the page.</p></div>"#;
        for (method, params) in [("reforge", json!({})), ("forge", json!({}))] {
            fake.take_calls();
            assert_eq!(rpc_json(&browser, method, params)["ok"], true, "{method}");
            let id = (fake.take_calls().into_iter())
                .find_map(|c| match c {
                    Call::PageSource { id, view } if view == A => Some(id),
                    _ => None,
                })
                .unwrap();
            fake.script([EngineEvent::PageSource {
                id,
                html: Some(html.into()),
            }]);
            fake.replay(&browser);
            let state = rpc_json(&browser, "ready", json!({}));
            assert_eq!(state["forge"]["status"], RESTRICTED_STATUS, "{method}");
            assert!(!(fake.take_calls().iter()).any(|c| matches!(c, Call::Navigate(A, _))));
        }
        assert_eq!(*asked.lock().unwrap(), 0);
    }

    #[test]
    fn forge_writes_a_fix_in_three_rounds() {
        let answers = [
            r#"{"site": "evil.example", "filters": ["news.example##.ad-rail"]}"#,
            "```json
{\"filters\": [\"news.example##.article-body\"]}
```",
            r#"{"purpose": ["ads"], "filters": ["news.example##.ad-rail", "||ads.example^"]}"#,
        ];
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let heard = Arc::clone(&asked);
        let base = crate::ai::tests::serve(move |body| {
            let mut heard = heard.lock().unwrap();
            heard.push(body["messages"][1]["content"].as_str().unwrap().to_owned());
            let text = answers[(heard.len() - 1).min(2)];
            json!({ "choices": [{ "message": { "content": text } }] })
        });
        let config = json!({ "mode": "local", "base": base, "roles": { "think": "t" } });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let mut ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        ai.load_index(Vec::new());
        let start = Start {
            ai,
            ..with_urls(&["https://www.news.example/story"])
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let main = frame("main", "https://www.news.example/story");
        let health = |text: u32| {
            json!({ "t": "health", "text": text, "fixes": [], "missing": [], "failed": [] })
                .to_string()
        };
        let page_start = || {
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
        };
        page_start();
        browser.on_agent_message(A, &main, &health(5000));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(state["forge"]["busy"], false);
        assert_eq!(state["forge"]["to"], "the AI on this computer");
        fake.take_calls();
        assert_eq!(rpc_json(&browser, "forge", json!({}))["ok"], true);
        let id = (fake.take_calls().into_iter())
            .find_map(|c| match c {
                Call::PageSource { id, view } if view == A => Some(id),
                _ => None,
            })
            .unwrap();
        let html =
            "<body><div class=\"ad-rail\">Buy</div><div class=\"article-body\">Story</div></body>";
        fake.script([EngineEvent::PageSource {
            id,
            html: Some(html.into()),
        }]);
        fake.replay(&browser);
        // Wakes until the recipe whose first rule is `first` is on trial.
        let on_trial = |first: &str| {
            let begun = Instant::now();
            loop {
                fake.script([EngineEvent::Woken]);
                fake.replay(&browser);
                let fixes = site_fixes(&browser);
                if fixes
                    .iter()
                    .any(|f| f.1 == "forge" && f.2["filters"][0] == first)
                {
                    return;
                }
                assert!(
                    begun.elapsed() < std::time::Duration::from_secs(5),
                    "no trial of {first}: {} {:?} {}",
                    rpc_json(&browser, "ready", json!({}))["forge"],
                    fixes,
                    asked.lock().unwrap().len()
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        // Round 1 refused (it named a site); round 2's recipe hides the article.
        on_trial("news.example##.article-body");
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["forge"]["status"],
            "Trying the AI's fix…"
        );
        page_start();
        browser.on_agent_message(A, &main, &health(1000));
        assert!(
            !site_fixes(&browser).iter().any(|f| f.1 == "forge"),
            "taken back"
        );
        on_trial("news.example##.ad-rail");
        page_start();
        browser.on_agent_message(A, &main, &health(4900));
        let state = rpc_json(&browser, "ready", json!({}));
        let status = state["forge"]["status"].as_str().unwrap();
        assert!(status.starts_with("Fixed"), "{status}");
        assert_eq!(state["forge"]["busy"], false);
        let fixes = site_fixes(&browser);
        let kept = fixes.iter().find(|f| f.1 == "forge").unwrap();
        assert_eq!(kept.0, "forge:news.example:1");
        assert_eq!(
            kept.2["fingerprint"],
            json!({ "selectors": [".ad-rail"], "hosts": ["ads.example"] })
        );
        // What the model was told: the page as untrusted data, then why each round failed.
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 3);
        assert!(asked[0].contains("<untrusted_page_content") && asked[0].contains("article-body"));
        assert!(asked[1].contains("your answer was refused") && asked[1].contains("`site`"));
        assert!(asked[2].contains("the page lost 80% of its text"));
    }

    /// Upkeep's re-ask (D105): switched on, a fix that drifts is written again without a
    /// click, at background priority, and tried on the site's next page, not by a reload.
    #[test]
    fn a_drifted_ai_fix_is_asked_again_without_a_click_when_switched_on() {
        let asked = Arc::new(Mutex::new(0));
        let heard = Arc::clone(&asked);
        let base = crate::ai::tests::serve(move |_| {
            *heard.lock().unwrap() += 1;
            let text = r#"{"purpose": ["ads"], "filters": ["news.example##.ad-slot"]}"#;
            json!({ "choices": [{ "message": { "content": text } }] })
        });
        let config =
            json!({ "mode": "local", "base": base, "roles": { "think": "t" }, "reask": true });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        let limits = renegade_recipes::Limits::from_json(include_str!(
            "../../../packs/shield-core/recipe-limits.json"
        ))
        .unwrap();
        let mut recipes = crate::recipes::Recipes::open(Vec::new(), limits);
        let fix = json!({ "filters": ["news.example##.ad-rail"] });
        (recipes.add(&memory(), Origin::Forge, "news.example", fix, "2026-11-27")).unwrap();
        let start = Start {
            ai,
            recipes,
            ..with_urls(&["https://www.news.example/story"])
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let main = frame("main", "https://www.news.example/story");
        let visit = |failed: &[&str]| {
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
            let health = json!({ "t": "health", "text": 5000, "fixes": [], "missing": [], "failed": failed });
            browser.on_agent_message(A, &main, &health.to_string());
        };
        let page_source = |fake: &FakeEngine| {
            (fake.take_calls().into_iter()).find_map(|c| match c {
                Call::PageSource { id, view } if view == A => Some(id),
                _ => None,
            })
        };
        fake.take_calls();
        visit(&["match .ad-rail"]);
        visit(&["match .ad-rail"]);
        assert_eq!(page_source(&fake), None, "not drifted yet");
        visit(&["match .ad-rail"]);
        let id = page_source(&fake).expect("the page read for the re-ask");
        let html = "<body><div class=\"ad-slot\">Buy</div><p>Story</p></body>";
        fake.script([EngineEvent::PageSource {
            id,
            html: Some(html.into()),
        }]);
        fake.replay(&browser);
        let begun = Instant::now();
        while !site_fixes(&browser)
            .iter()
            .any(|f| f.0 == "forge:news.example:2")
        {
            assert!(
                begun.elapsed() < std::time::Duration::from_secs(5),
                "no new fix"
            );
            fake.script([EngineEvent::Woken]);
            fake.replay(&browser);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Not reloaded under the user: the next page of the site is the trial.
        assert!(
            !fake
                .take_calls()
                .iter()
                .any(|c| matches!(c, Call::Nav(A, Nav::ReloadFresh)))
        );
        visit(&[]);
        let status = rpc_json(&browser, "ready", json!({}))["forge"]["status"].clone();
        assert!(status.as_str().unwrap().starts_with("Fixed"), "{status}");
        assert_eq!(*asked.lock().unwrap(), 1);
        // Once a site in a run: drifting again asks nothing.
        fake.take_calls();
        for _ in 0..3 {
            visit(&["match .ad-slot"]);
        }
        assert_eq!(page_source(&fake), None);
    }

    /// Upkeep's schedule (D148): off by default; on, while the user is away, the site due loads
    /// in a hidden, muted view in the persona it was visited in (never a burner), one at a
    /// time; the verifier's look ends it, or the timeout; once a day; never in the history.
    #[test]
    fn upkeep_checks_each_sites_fix_in_a_hidden_view_once_a_day_when_on_and_away() {
        let identity =
            IdentityPack::from_json(include_str!("../../../packs/identity/characters.json"))
                .unwrap();
        let me = Persona::new(&identity, Some("Me"), false, &[]).unwrap();
        let work = Persona::new(&identity, Some("Work"), false, &[]).unwrap();
        let config = json!({ "mode": "local", "base": "http://127.0.0.1:9", "roles": { "think": "t" }, "reask": true });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        let limits = renegade_recipes::Limits::from_json(include_str!(
            "../../../packs/shield-core/recipe-limits.json"
        ))
        .unwrap();
        let mut recipes = crate::recipes::Recipes::open(Vec::new(), limits);
        for site in ["news.example", "shop.example"] {
            let fix = json!({ "filters": [format!("{site}##.ad-rail")] });
            (recipes.add(&memory(), Origin::Forge, site, fix, "2026-11-27")).unwrap();
        }
        let story = "https://www.news.example/story";
        let start = Start {
            ai,
            recipes,
            personas: vec![me.clone(), work.clone()],
            identity: Some(identity),
            session: vec![Session {
                window: None,
                tabs: vec![SavedTab {
                    url: story.into(),
                    title: "Story".into(),
                    persona: work.id.clone(),
                    ..SavedTab::default()
                }],
                active: 0,
                ..Session::default()
            }],
            ..Start::default()
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        fake.script([EngineEvent::AddressChanged {
            view: A,
            url: story.into(),
        }]);
        fake.replay(&browser);
        // Two of the user's pages missed the fix (D98). Visits count as checks: made a day old
        // here.
        let health = json!({ "t": "health", "text": 5000, "fixes": [], "missing": [], "failed": ["match .ad-rail"] });
        for _ in 0..2 {
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
            browser.on_agent_message(A, &frame("main", story), &health.to_string());
        }
        browser.lock().recipes.checked.clear();
        fake.take_calls();
        let tick = || {
            fake.script([EngineEvent::Woken]);
            fake.replay(&browser);
        };
        let created = |fake: &FakeEngine| -> Vec<(ViewId, ViewOptions)> {
            (fake.take_calls().into_iter())
                .filter_map(|call| match call {
                    Call::CreateView { view, opts } => Some((view, opts)),
                    _ => None,
                })
                .collect()
        };
        browser.lock().away = || true;
        // Off by default.
        tick();
        assert!(created(&fake).is_empty());
        browser
            .lock()
            .settings_rpc("aiUpkeep", &json!({ "on": true }));
        // Not while the user is at the computer.
        browser.lock().away = || false;
        tick();
        assert!(created(&fake).is_empty());
        browser.lock().away = || true;
        tick();
        let made = created(&fake);
        assert_eq!(made.len(), 1);
        let (check, opts) = made[0].clone();
        assert_eq!(opts.url, story, "the site's latest page");
        assert_eq!(opts.persona, work.id, "in the persona it was visited in");
        assert!(!opts.visible && !opts.burner);
        // One at a time.
        tick();
        assert!(created(&fake).is_empty());
        // Muted; not a tab of the window, nor a visit.
        fake.script([
            EngineEvent::PageStarted { view: check },
            EngineEvent::AddressChanged {
                view: check,
                url: "https://www.news.example/moved".into(),
            },
        ]);
        fake.replay(&browser);
        assert!(
            fake.take_calls()
                .contains(&Call::PageCommand(check, PageCommand::Mute))
        );
        assert_eq!(
            rpc_json(&browser, "ready", json!({}))["tabs"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(browser.lock().history.pages().len(), 1);
        // The verifier looked: a third miss in a row (D98), so the fix drifted, and Forge reads
        // the page to write it again (D105). The view stays until it has.
        browser.on_agent_message(check, &frame("main", story), &health.to_string());
        let calls = fake.take_calls();
        assert!(!calls.contains(&Call::CloseView(check)));
        let id = (calls.into_iter())
            .find_map(|c| match c {
                Call::PageSource { id, view } if view == check => Some(id),
                _ => None,
            })
            .expect("the hidden page read for the re-ask");
        let html = "<body><div class=\"ad-slot\">Buy</div><p>Story</p></body>";
        fake.script([EngineEvent::PageSource {
            id,
            html: Some(html.into()),
        }]);
        fake.replay(&browser);
        assert!(fake.take_calls().contains(&Call::CloseView(check)));
        let settings = settings_request("get", json!({}), "renegade://settings/", true);
        let got: Value = serde_json::from_slice(&browser.on_page_request(settings).body).unwrap();
        let news = (got["recipes"].as_array().unwrap().iter())
            .find(|r| r["site"] == "news.example")
            .unwrap();
        assert!(
            news["checked"].as_i64().is_some(),
            "the report's last check"
        );
        // The next site due: never visited, so its home page, in the first persona.
        tick();
        let made = created(&fake);
        assert_eq!(made.len(), 1);
        let (shop, opts) = made[0].clone();
        assert_eq!(opts.url, "https://shop.example/");
        assert_eq!(opts.persona, me.id);
        // Out of time: closed.
        browser.lock().check.as_mut().unwrap().began -= 120_000;
        tick();
        assert!(fake.take_calls().contains(&Call::CloseView(shop)));
        // Both checked today: nothing is due until tomorrow.
        tick();
        assert!(created(&fake).is_empty());
        assert!(browser.lock().check.is_none());
    }

    #[test]
    fn an_automatic_recipe_that_breaks_the_page_fails_its_trial_and_reloads_twice_at_most() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        let main = frame("main", "https://www.news.example/story");
        let health = |text: u32| {
            json!({ "t": "health", "text": text, "fixes": [], "missing": [], "failed": [] })
                .to_string()
        };
        let start = || {
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
        };
        let reinsert = json!({ "t": "reinsert", "rule": ".ad", "scripts": ["https://cdn.ads.example/tag.js"] });
        // The page as it was: 5000 characters; then the script is refused, from the next load.
        start();
        browser.on_agent_message(A, &main, &health(5000));
        browser.on_agent_message(A, &main, &reinsert.to_string());
        assert_eq!(site_fixes(&browser)[0].0, "auto:news.example:1");
        // Not judged on the page it was made on.
        browser.on_agent_message(A, &main, &health(100));
        assert_eq!(site_fixes(&browser).len(), 1);
        // The next page lost most of its text: taken back, and the page reloaded.
        fake.take_calls();
        start();
        browser.on_agent_message(A, &main, &health(1000));
        assert!(site_fixes(&browser).is_empty());
        assert!(fake.take_calls().contains(&Call::Nav(A, Nav::ReloadFresh)));
        assert!(panel_rules(&browser).contains(
            &"verifier: took back auto:news.example:1: the page broke with it".to_owned()
        ));
        // A fix that keeps the page whole passes.
        start();
        browser.on_agent_message(A, &main, &health(5000));
        browser.on_agent_message(A, &main, &reinsert.to_string());
        start();
        browser.on_agent_message(A, &main, &health(4800));
        assert_eq!(site_fixes(&browser).len(), 1);
        assert!(
            panel_rules(&browser)
                .iter()
                .any(|r| r.ends_with("passed its trial"))
        );
    }

    #[test]
    fn a_tracking_pixel_is_refused_on_its_site_from_the_next_load() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        let image = |url: &str, page: &str| Request {
            view: Some(A),
            url: url.into(),
            method: "GET".into(),
            source: page.into(),
            page: page.into(),
            kind: ResourceKind::Image,
            identity: String::new(),
            referrer: String::new(),
        };
        let story = "https://www.news.example/story";
        let loaded = |url: &str, mime: &str, bytes: i64| EngineEvent::Loaded {
            view: A,
            request: image(url, story),
            mime: mime.into(),
            bytes,
        };
        // A photo, then a pixel, twice.
        fake.script([
            loaded(
                "https://cdn.photos.example/a.jpg?w=800",
                "image/jpeg",
                48_000,
            ),
            loaded("https://px.tracker.example/p.gif?id=1", "image/gif", 43),
            loaded("https://px.tracker.example/p.gif?id=2", "image/gif", 43),
        ]);
        fake.replay(&browser);
        let fixes = site_fixes(&browser);
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].0, "auto:news.example:1");
        assert_eq!(
            fixes[0].2["filters"],
            json!(["||px.tracker.example/p.gif^$image,domain=news.example"])
        );
        let entry = "tracking pixel https://px.tracker.example/p.gif: refused from the next load";
        assert!(panel_rules(&browser).contains(&entry.to_owned()));
        // Refused from now on, on that site; elsewhere it is only measured again.
        let pixel = "https://px.tracker.example/p.gif?id=3";
        assert_eq!(browser.on_request(&image(pixel, story)), Verdict::Block);
        let elsewhere = browser.on_request(&image(pixel, "https://shop.example/"));
        assert!(matches!(
            elsewhere,
            Verdict::Rewrite(renegade_engine::Rewrite { measure: true, .. })
        ));
    }

    #[test]
    fn a_page_that_errs_without_the_parameters_shield_took_off_is_loaded_as_asked() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        let asked = "https://shop.example/item?id=3&utm_source=news";
        let cleaned = "https://shop.example/item?id=3";
        let document = |url: &str, verdict: Verdict| EngineEvent::Requests {
            view: A,
            requests: vec![(
                Request {
                    view: Some(A),
                    url: url.into(),
                    kind: ResourceKind::MainFrame,
                    ..Request::default()
                },
                verdict,
            )],
        };
        let rewritten = Verdict::Rewrite(renegade_engine::Rewrite {
            url: Some(cleaned.into()),
            gpc: true,
            cookies: true,
            ..Default::default()
        });
        // The request is reported before the page starts, and so is the one the engine
        // redirected to the cleaned address.
        let sent_on = Verdict::Rewrite(renegade_engine::Rewrite {
            gpc: true,
            cookies: true,
            ..Default::default()
        });
        fake.script([
            document(asked, rewritten),
            document(cleaned, sent_on),
            EngineEvent::PageStarted { view: A },
        ]);
        fake.replay(&browser);
        let main = Frame {
            id: "main".into(),
            url: cleaned.into(),
            main: true,
            page: cleaned.into(),
        };
        let health = |status: u16| {
            json!({ "t": "health", "text": 40, "fixes": [], "missing": [], "failed": [], "status": status })
                .to_string()
        };
        fake.take_calls();
        browser.on_agent_message(A, &main, &health(404));
        assert!(fake.take_calls().contains(&Call::Navigate(A, asked.into())));
        // In the ledger of the page loaded as asked, which starts before the tab's address
        // changes (found live).
        fake.script([
            EngineEvent::PageStarted { view: A },
            EngineEvent::AddressChanged {
                view: A,
                url: asked.into(),
            },
        ]);
        fake.replay(&browser);
        let entry = "verifier: the page came back with an error (404) without the parameters Shield took off: loaded as asked, from now on (verifier:shop.example:1)";
        assert!(
            panel_rules(&browser).contains(&entry.to_owned()),
            "{:?}",
            panel_rules(&browser)
        );
        // For good: the site's verifier recipe keeps the place as asked, whatever the query.
        let fixes = site_fixes(&browser);
        assert_eq!(fixes[0].0, "verifier:shop.example:1");
        // (Shield's own test, `a_document_the_verifier_keeps_is_loaded_as_asked`, checks what the
        // pattern keeps: these tests load no tracking parameters.)
        assert_eq!(fixes[0].2["asked"], json!(["*://shop.example/item?*"]));
        assert_eq!(
            asked_pattern("http://news.example:8080?x=1"),
            "*://news.example/?*"
        );
        // A page Shield sent as asked, or one that came back fine, is left alone.
        let other = "https://shop.example/gone?id=5";
        fake.script([
            document(other, Verdict::Allow),
            EngineEvent::PageStarted { view: A },
        ]);
        fake.replay(&browser);
        let gone = Frame {
            url: other.into(),
            page: other.into(),
            ..main.clone()
        };
        browser.on_agent_message(A, &gone, &health(404));
        browser.on_agent_message(A, &gone, &health(200));
        let calls = fake.take_calls();
        assert!(
            !calls.iter().any(|c| matches!(c, Call::Navigate(..))),
            "{calls:?}"
        );
    }

    #[test]
    fn the_verifier_reloads_a_page_twice_at_most() {
        let (fake, browser) = started();
        rpc(&browser, "ready", json!({}));
        let main = frame("main", "https://www.news.example/story");
        let health = |text: u32| {
            json!({ "t": "health", "text": text, "fixes": [], "missing": [], "failed": [] })
                .to_string()
        };
        let reinsert = |n: u32| {
            json!({ "t": "reinsert", "rule": format!(".ad{n}"), "scripts": [format!("https://cdn.ads.example/tag{n}.js")] }).to_string()
        };
        let mut reloads = 0;
        for n in 0..3 {
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
            browser.on_agent_message(A, &main, &health(5000));
            browser.on_agent_message(A, &main, &reinsert(n));
            fake.take_calls();
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
            browser.on_agent_message(A, &main, &health(100));
            reloads += fake
                .take_calls()
                .iter()
                .filter(|c| **c == Call::Nav(A, Nav::ReloadFresh))
                .count();
        }
        assert_eq!(reloads, 2);
        assert!(
            panel_rules(&browser)
                .contains(&"verifier: needs attention (reloaded twice)".to_owned())
        );
        // AI off and no extractor for the site: the hint (D106), no offer to rebuild.
        let hint = rpc_json(&browser, "ready", json!({}))["hint"].clone();
        assert_eq!(
            (&hint["id"], &hint["rebuild"]),
            (&json!("clean"), &json!(false))
        );
    }

    #[test]
    fn a_page_the_verifier_gives_up_on_offers_its_rebuild() {
        let dir = TempDb::new("rebuild-offer");
        let config =
            json!({ "mode": "local", "base": "http://127.0.0.1:9/", "roles": { "think": "t" } });
        let ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            Box::new(renegade_vault::MemoryKeystore::default()),
        );
        let start = Start {
            ai,
            reports: dir.0.join("reports"),
            ..with_urls(&["https://www.news.example/story"])
        };
        let fake = FakeEngine::new();
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let main = frame("main", "https://www.news.example/story");
        let health = |text: u32| {
            json!({ "t": "health", "text": text, "fixes": [], "missing": [], "failed": [] })
                .to_string()
        };
        // The verifier reloads the page for each ad script put back, twice, then gives up.
        for n in 0..3 {
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
            browser.on_agent_message(A, &main, &health(5000));
            let reinsert = json!({ "t": "reinsert", "rule": format!(".ad{n}"), "scripts": [format!("https://cdn.ads.example/tag{n}.js")] });
            browser.on_agent_message(A, &main, &reinsert.to_string());
            fake.script([EngineEvent::PageStarted { view: A }]);
            fake.replay(&browser);
            browser.on_agent_message(A, &main, &health(100));
        }
        // AI on: the line offers Forge's fix and the rebuild (D109); Rebuild reads the page.
        let offer = rpc_json(&browser, "ready", json!({}))["hint"].clone();
        assert_eq!(
            (&offer["id"], &offer["forge"], &offer["rebuild"]),
            (&json!("clean"), &json!(true), &json!(true))
        );
        assert_eq!(
            offer["text"],
            "This page can't be fully cleaned. Rebuild it without the ads?"
        );
        fake.take_calls();
        let answer = rpc_json(&browser, "hint", json!({ "answer": "rebuild" }));
        assert_eq!(answer["ok"], true);
        assert!((fake.take_calls().iter()).any(|c| matches!(c, Call::PageSource { view: A, .. })));
        let state = rpc_json(&browser, "ready", json!({}));
        assert_eq!(
            (&state["hint"], &state["forge"]["busy"]),
            (&Value::Null, &json!(true))
        );
    }

    #[test]
    fn the_settings_page_imports_site_fixes_that_reach_the_page_agent() {
        let (_, browser) = started();
        let ask = |command: &str, body: Value| {
            let request = settings_request(command, body, "renegade://settings/", true);
            serde_json::from_slice::<Value>(&browser.on_page_request(request).body).unwrap()
        };
        let main = frame("main", "https://www.news.example/story");
        let steps = || {
            let answer = browser
                .on_agent_message(A, &main, r#"{"t":"start"}"#)
                .unwrap();
            serde_json::from_str::<Value>(&answer).unwrap()["steps"].clone()
        };
        let recipe =
            json!({ "site": "news.example", "steps": [{ "do": "remove", "sel": "#wall" }] });
        let imported = ask("importRecipe", json!({ "json": recipe.to_string() }));
        assert_eq!(imported["id"], "user:news.example:1");
        assert_eq!(ask("get", json!({}))["recipes"][0]["steps"], 1);
        assert_eq!(ask("get", json!({}))["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(steps()[0]["id"], "user:news.example:1");
        // The site card lists the site's fixes, and switches one off as Settings does.
        let card = |browser: &Browser<FakeEngine>| -> Value {
            serde_json::from_slice(&rpc(browser, "siteCard", json!({})).body).unwrap()
        };
        browser.on_event(EngineEvent::AddressChanged {
            view: A,
            url: "https://www.news.example/story".into(),
        });
        assert_eq!(card(&browser)["site"], "news.example");
        assert_eq!(card(&browser)["fixes"][0]["id"], "user:news.example:1");
        browser.on_event(EngineEvent::AddressChanged {
            view: A,
            url: "https://other.example/".into(),
        });
        assert_eq!(card(&browser)["fixes"], json!([]));
        let refused = ask(
            "importRecipe",
            json!({ "json": "{\"site\": \"news.example\", \"x\": 1}" }),
        );
        assert!(refused["error"].as_str().unwrap().contains("unknown field"));
        let id = json!({ "id": "user:news.example:1" });
        let off = rpc(
            &browser,
            "setRecipe",
            json!({ "id": "user:news.example:1", "on": false }),
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&off.body).unwrap()["ok"],
            true
        );
        assert_eq!(steps(), json!([]));
        assert!(ask("rollBackRecipe", id.clone())["error"].is_string());
        assert_eq!(ask("deleteRecipe", id.clone())["ok"], true);
        assert_eq!(ask("get", json!({}))["recipes"], json!([]));
        assert!(ask("deleteRecipe", id)["error"].is_string());
    }

    #[test]
    fn the_settings_page_lists_the_filter_lists_and_switches_them() {
        let (fake, browser) = started();
        let ask = |command: &str, body: Value| {
            let reply = browser.on_page_request(settings_request(
                command,
                body,
                "renegade://settings/",
                true,
            ));
            serde_json::from_slice::<Value>(&reply.body).unwrap()
        };
        assert_eq!(ask("get", json!({}))["lists"], json!([]));
        assert!(ask("setList", json!({ "id": "nope", "on": true }))["error"].is_string());
        assert!(ask("setList", json!({ "id": "nope" }))["error"].is_string());
        assert_eq!(ask("updateLists", json!({}))["ok"], true);
        assert!(
            fake.take_calls()
                .iter()
                .all(|c| !matches!(c, Call::Fetch { .. }))
        );
        let from_test = browser.on_page_request(settings_request(
            "setList",
            json!({ "id": "easylist", "on": false }),
            "renegade://test/",
            true,
        ));
        assert_eq!(from_test.status, 403);
    }

    #[test]
    fn a_sign_in_that_worked_is_offered_in_the_shell_and_saved() {
        let fake = FakeEngine::new();
        let vault = renegade_vault::Vault::open(
            std::path::Path::new(":memory:"),
            &renegade_vault::MemoryKeystore::default(),
        )
        .unwrap();
        let start = Start {
            logins: Logins::new(Some(vault), Vec::new()),
            ..with_urls(&["a", "b"])
        };
        let browser = Browser::new(fake.clone(), engines(), memory(), start, no_lists());
        fake.script([EngineEvent::Ready]);
        fake.replay(&browser);
        rpc(&browser, "ready", json!({}));
        let page = "https://site.test/login";
        let main = Frame {
            id: "main".into(),
            url: page.into(),
            main: true,
            page: page.into(),
        };
        let submit = r#"{"t":"vault.submit","username":"me","password":"pw"}"#;
        assert_eq!(browser.on_agent_message(A, &main, submit), None);
        browser.on_event(EngineEvent::PageStarted { view: A });
        let settled = r#"{"t":"vault.settled","password":false}"#;
        browser.on_agent_message(A, &main, settled);
        let login = &last_state(&fake)["login"];
        assert_eq!(login["site"], "site.test");
        assert_eq!(login["username"], "me");
        assert!(!last_state(&fake).to_string().contains("\"pw\""));

        assert_eq!(
            rpc(&browser, "login", json!({ "choice": "save" })).status,
            200
        );
        assert_eq!(last_state(&fake)["login"], Value::Null);
        assert_eq!(browser.lock().logins.saved("site.test"), 1);
        // The site card lists the usernames saved for the showing page's site.
        browser.on_event(EngineEvent::AddressChanged {
            view: A,
            url: "https://www.site.test/".into(),
        });
        let card: Value =
            serde_json::from_slice(&rpc(&browser, "siteCard", json!({})).body).unwrap();
        assert_eq!(card["logins"], json!(["me"]));

        // Back on the site: a login field of the top frame lists it under the field; a pick
        // fills it in the top frame.
        browser.on_event(EngineEvent::AddressChanged {
            view: A,
            url: page.into(),
        });
        rpc(
            &browser,
            "layout",
            json!({ "x": 200, "y": 50, "width": 1000, "height": 700 }),
        );
        fake.take_calls();
        let focus = r#"{"t":"vault.focus","x":10,"y":20,"width":300,"height":30,"new":false,"contact":false}"#;
        let inner = Frame {
            id: "inner".into(),
            main: false,
            ..main.clone()
        };
        browser.on_agent_message(A, &inner, focus);
        assert!(
            fake.take_calls().is_empty(),
            "a frame inside the page lists nothing"
        );
        browser.on_agent_message(A, &main, focus);
        let calls = fake.take_calls();
        assert!(calls.iter().any(|c| matches!(c, Call::CreatePopup { .. })));
        let under = Rect {
            x: 210,
            y: 100,
            width: 300,
            height: 40,
        };
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, Call::SetBounds(_, r) if *r == under))
        );
        let listed = calls
            .iter()
            .any(|c| matches!(c, Call::RunScript(_, js) if js.contains("\"me\"")));
        assert!(
            listed
                && !calls
                    .iter()
                    .any(|c| matches!(c, Call::RunScript(_, js) if js.contains("\"pw\"")))
        );
        // A click on the list deactivates the window, and the field hears it lost the
        // keyboard, before the pick comes (D115): the pick still fills.
        browser.on_event(EngineEvent::FocusChanged(None));
        browser.on_agent_message(A, &main, r#"{"t":"vault.blur"}"#);
        rpc(&browser, "listPick", json!({ "index": 0 }));
        let filled = |submit: &str| {
            let end = format!(r#"("https://site.test", "me", "pw", {submit}, false)"#);
            move |c: &Call| matches!(c, Call::RunScript(view, js) if *view == A && js.ends_with(&end))
        };
        assert!(fake.take_calls().iter().any(filled("false")));

        // A page that asks for the password: "Sign in as".
        browser.on_agent_message(A, &main, r#"{"t":"vault.settled","password":true}"#);
        assert_eq!(last_state(&fake)["signInAs"], "me");
        rpc(&browser, "signInAs", json!({}));
        assert!(fake.take_calls().iter().any(filled("true")));
        assert_eq!(last_state(&fake)["signInAs"], Value::Null);
    }
}
