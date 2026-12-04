//! SQLite access, settings and schema migrations (ARCHITECTURE §10, D7): `profile/renegade.db`.
//!
//! Crash safety: the database runs in WAL mode and every change is one transaction, so a crash or
//! a killed process leaves either the old state or the new one, never a mix, and loses nothing
//! that was committed. (`synchronous = NORMAL`: after a power cut the last few commits may be
//! missing, but the file is never corrupt.)
//!
//! Only one thread writes: [`Store::into_writer`] moves the connection to a writer thread, so the
//! UI thread never waits for the disk.
#![forbid(unsafe_code)]

use log::error;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("the database is from a newer Renegade (schema {found}, this one knows {known})")]
    TooNew { found: i64, known: i64 },
    #[error("backup: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// The numbered migrations, in order. Each runs once, in its own transaction; the database
/// remembers the last one in `user_version`. Never edit one that has shipped: add the next.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_settings_and_session.sql"),
    include_str!("../migrations/0002_shield_site.sql"),
    include_str!("../migrations/0003_recipe.sql"),
    include_str!("../migrations/0004_persona.sql"),
    include_str!("../migrations/0005_history.sql"),
    include_str!("../migrations/0006_tab_persona.sql"),
    include_str!("../migrations/0007_picks.sql"),
    include_str!("../migrations/0008_persona_site.sql"),
    include_str!("../migrations/0009_tab_tree.sql"),
    include_str!("../migrations/0010_visit_persona.sql"),
    include_str!("../migrations/0011_vault_site.sql"),
    include_str!("../migrations/0012_shelf.sql"),
    include_str!("../migrations/0013_persona_truth.sql"),
    include_str!("../migrations/0014_tab_viewed.sql"),
    include_str!("../migrations/0015_named_session.sql"),
    include_str!("../migrations/0016_bounce.sql"),
    include_str!("../migrations/0017_bookmark.sql"),
    include_str!("../migrations/0018_reserved.sql"),
    include_str!("../migrations/0019_embedding.sql"),
    include_str!("../migrations/0020_session_summary.sql"),
    include_str!("../migrations/0021_tab_group.sql"),
    include_str!("../migrations/0022_named_session_group.sql"),
    include_str!("../migrations/0023_windows.sql"),
    include_str!("../migrations/0024_scroll.sql"),
    include_str!("../migrations/0025_persona_symbol.sql"),
    include_str!("../migrations/0026_favicon.sql"),
    include_str!("../migrations/0027_session_backup.sql"),
    include_str!("../migrations/0028_group_folded.sql"),
    include_str!("../migrations/0029_window_layout.sql"),
    include_str!("../migrations/0030_closed_window.sql"),
    include_str!("../migrations/0031_space.sql"),
    include_str!("../migrations/0032_download.sql"),
];

/// Site icons go with the last of their site's history (D159), unless a tab kept (open, saved
/// in a session, on the shelf, in a closed window) still shows that host. ponytail: the hosts are matched with
/// LIKE on the tabs' addresses, a scan per icon; fine for thousands of icons and tabs.
const FORGET_FAVICONS: &str = "DELETE FROM favicon WHERE site NOT IN (SELECT site FROM destination)
    AND NOT EXISTS (SELECT 1 FROM tabs WHERE url LIKE '%//' || favicon.host || '/%')
    AND NOT EXISTS (SELECT 1 FROM named_session_tab WHERE url LIKE '%//' || favicon.host || '/%')
    AND NOT EXISTS (SELECT 1 FROM shelf WHERE url LIKE '%//' || favicon.host || '/%')
    AND NOT EXISTS (SELECT 1 FROM closed_tabs WHERE url LIKE '%//' || favicon.host || '/%')";

/// A setting: a key, and the type of its value.
pub struct Setting<T> {
    pub key: &'static str,
    value: PhantomData<fn() -> T>,
}

impl<T> Setting<T> {
    pub const fn new(key: &'static str) -> Self {
        Self {
            key,
            value: PhantomData,
        }
    }
}

impl<T> Clone for Setting<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Setting<T> {}

/// A type a setting can hold. Stored as text.
pub trait Value: Sized {
    fn to_text(&self) -> String;
    fn from_text(text: &str) -> Option<Self>;
}

impl Value for String {
    fn to_text(&self) -> String {
        self.clone()
    }

    fn from_text(text: &str) -> Option<Self> {
        Some(text.to_owned())
    }
}

impl Value for bool {
    fn to_text(&self) -> String {
        self.to_string()
    }

    fn from_text(text: &str) -> Option<Self> {
        text.parse().ok()
    }
}

/// The window's position and size in screen DIP, from when it was last not maximized, and its
/// own layout (D165).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    /// The monitor it was on, its whole rectangle in screen DIP: x, y, width, height.
    pub screen: Option<[i32; 4]>,
    /// Its tabs along the top (`true`) or down the side; `None`: the default for new windows.
    pub strip: Option<bool>,
    /// Its sidebar's width in DIP; `None`: the default.
    pub sidebar_width: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    /// Its persona's id.
    pub persona: String,
    /// The tab it was opened from: an index into [`Session::tabs`], earlier than its own.
    pub parent: Option<usize>,
    pub pinned: bool,
    /// The name the user gave the trail this tab starts.
    pub trail: Option<String>,
    /// When it was last viewed, in milliseconds since 1970; 0 if not known.
    pub last_viewed: i64,
    /// The manual group it is in. A group's tabs follow one another.
    pub group: Option<TabGroup>,
    /// Where its page was scrolled, in CSS pixels (x, y).
    pub scroll: (i32, i32),
}

/// A manual tab group (D136): its id, unique among the saved tabs' groups, its name and colour.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabGroup {
    pub id: i64,
    pub name: String,
    /// One of the shell's group colours, by name.
    pub colour: String,
    /// Folded to its chip or line (D164); kept in the session, not in named sessions.
    pub folded: bool,
}

/// The most windows a saved session opens again: a damaged database cannot open thousands.
const MAX_WINDOWS: usize = 64;

/// What comes back of one window at the next start: the window and its tabs. The saved session
/// is one of these a window (D140).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub window: Option<WindowBounds>,
    pub tabs: Vec<SavedTab>,
    /// Index into `tabs` of the tab that showed.
    pub active: usize,
    /// The space it holds (D171): the window's, or a parked one's.
    pub space: Option<i64>,
    /// A space shown in no window: its tabs only, no window to open.
    pub parked: bool,
}

/// A space (D171): a named set of tabs a window shows, one at a time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Space {
    pub id: i64,
    pub name: String,
    /// An emoji or symbol, as a persona's (D158).
    pub symbol: String,
    /// One of the shell's group colours, by name.
    pub colour: String,
    /// The persona new tabs in it open as; `None`: as the showing tab's.
    pub persona: Option<String>,
}

/// The most recently closed windows kept (D167).
pub const CLOSED_WINDOWS: usize = 10;

/// A window that closed while others stayed open (D167): as it was when it began to close.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClosedWindow {
    /// When it closed, in milliseconds since 1970.
    pub closed_at: i64,
    pub session: Session,
}

/// A recipe as stored: its JSON, which the app validates again when it loads it, and copies of
/// the fields the store sorts and prunes by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRecipe {
    pub id: String,
    pub site: String,
    pub origin: String,
    pub version: u32,
    pub json: String,
    pub enabled: bool,
}

/// A destination of the history: a place the user thinks of as one thing (renegade-nav), with its
/// habit as it stood at `habit_ts` and the visits that counted towards it.
#[derive(Clone, Debug, PartialEq)]
pub struct DestinationRow {
    pub id: i64,
    pub prefix: String,
    pub name: String,
    pub site: String,
    pub habit: f64,
    pub habit_ts: i64,
    pub visits: u32,
}

/// A page of the history, in its destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlRow {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub destination: i64,
}

/// One visit to a page, written once it is over: when it began, how (renegade-nav's kinds), and
/// how long the page showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisitRow {
    pub url: i64,
    pub ts: i64,
    pub kind: String,
    pub dwell_ms: i64,
    /// The persona it was made in.
    pub persona: String,
}

/// A destination picked from the address bar after typing `prefix`, with its score as it stood
/// at `ts`.
#[derive(Clone, Debug, PartialEq)]
pub struct PickRow {
    pub prefix: String,
    pub destination: i64,
    pub score: f64,
    pub ts: i64,
}

/// How often a destination shown first for `prefix` was passed over for a lower row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DemoteRow {
    pub prefix: String,
    pub destination: i64,
    pub count: u32,
}

/// A change to the history. A batch is written in one transaction, in order: a row before the
/// rows that point to it.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryWrite {
    Destination(DestinationRow),
    Url(UrlRow),
    Visit(VisitRow),
    /// Deletes a destination with its pages and their visits.
    Forget(i64),
    Pick(PickRow),
    Demote(DemoteRow),
    /// Deletes the visits that began before this time, then the pages and destinations left
    /// with none (their picks and demotions with them).
    Expire(i64),
}

/// The history as it was kept: destinations, pages, what the address bar learned, and visits
/// (oldest first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredHistory {
    pub destinations: Vec<DestinationRow>,
    pub urls: Vec<UrlRow>,
    pub visits: Vec<VisitRow>,
    pub picks: Vec<PickRow>,
    pub demotes: Vec<DemoteRow>,
}

/// A persona as stored (`renegade-personas` checks it again when it loads it).
#[derive(Clone, PartialEq, Eq)]
pub struct StoredPersona {
    pub id: String,
    pub label: String,
    pub colour: String,
    pub glyph: String,
    pub character_json: String,
    pub seed: Vec<u8>,
    /// The emoji or symbol before its tabs; empty for none (migration 0025).
    pub symbol: String,
}

/// A page the user bookmarked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmark {
    pub id: i64,
    pub url: String,
    pub title: String,
    /// The folders it is in, joined with " / "; empty for none.
    pub folder: String,
    /// Milliseconds since 1970.
    pub added: i64,
}

/// The group in columns `at` (id), `at + 1` (name) and `at + 2` (colour) of `row`, if any.
fn tab_group(row: &rusqlite::Row, at: usize) -> rusqlite::Result<Option<TabGroup>> {
    Ok(match row.get::<_, Option<i64>>(at)? {
        Some(id) => Some(TabGroup {
            id,
            name: row.get::<_, Option<String>>(at + 1)?.unwrap_or_default(),
            colour: row.get::<_, Option<String>>(at + 2)?.unwrap_or_default(),
            folded: false,
        }),
        None => None,
    })
}

/// A session the user saved: a name and its tabs (of each, `url`, `title`, `persona`, `parent`,
/// `trail` and `group` are kept).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NamedSession {
    pub id: i64,
    pub name: String,
    /// Milliseconds since 1970.
    pub created: i64,
    pub tabs: Vec<SavedTab>,
    /// Where the user left off, in one line the AI wrote; empty until then, or without AI.
    pub summary: String,
}

/// A tab on the shelf: closed by the user, and restorable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfItem {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub persona: String,
    /// The name of the trail it was in, if it was in one.
    pub trail: Option<String>,
    /// Milliseconds since 1970.
    pub shelved_at: i64,
    /// Where its page was scrolled, in CSS pixels (x, y).
    pub scroll: (i32, i32),
}

/// A change to the shelf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShelfWrite {
    Add(ShelfItem),
    /// Restored, or removed: gone from the shelf.
    Remove(i64),
    /// The items shelved before this time are gone.
    Expire(i64),
}

/// Where a kept download stands (D172).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadStatus {
    InProgress,
    Done,
    Failed,
    Cancelled,
    /// Taken off the list by the user; the file is kept.
    Removed,
}

impl DownloadStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Removed => "removed",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "in_progress" => Self::InProgress,
            "done" => Self::Done,
            "cancelled" => Self::Cancelled,
            "removed" => Self::Removed,
            _ => Self::Failed,
        }
    }
}

/// A download in the downloads list (D172). Never a burner's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadRow {
    pub id: i64,
    pub url: String,
    pub name: String,
    pub path: String,
    /// Bytes: the whole file once known, else what arrived.
    pub size: i64,
    pub mime: String,
    /// The site of the page it came from.
    pub site: String,
    pub persona: String,
    /// Milliseconds since 1970.
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub state: DownloadStatus,
}

/// A change to the downloads list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadWrite {
    /// Added, or changed (its state, name, size).
    Save(DownloadRow),
    /// The rows begun before this time are gone, but not one still running (Clear history;
    /// `i64::MAX` for all of them).
    Clear(i64),
}

/// The account a persona is signed in as on a site, as last read from its pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaSite {
    pub persona: String,
    pub site: String,
    pub account: String,
    /// Milliseconds since 1970.
    pub last_seen: i64,
}

/// Bounce tracking's record of a persona's site: when the user last touched it, and when a tab
/// last passed through it without that (and the origin), in milliseconds since 1970, 0: never.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bounce {
    pub persona: String,
    pub site: String,
    pub touched: i64,
    pub bounced: i64,
    pub origin: String,
}

/// A site a persona tells the truth (truth mode): `scope` is `hardware`, `location` or
/// `everything`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaTruth {
    pub persona: String,
    pub site: String,
    pub scope: String,
}

// The seed stays out of logs and panic messages.
impl std::fmt::Debug for StoredPersona {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredPersona")
            .field("id", &self.id)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// How many versions of a site's recipe from one origin are kept, for rollback.
const RECIPE_VERSIONS: u32 = 5;

pub struct Store {
    connection: Connection,
}

impl Store {
    /// Opens (or creates) the database at `path` and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Self> {
        Self::setup(Connection::open(path)?)
    }

    /// A database that lives in memory, for tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(mut connection: Connection) -> Result<Self> {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        migrate(&mut connection, MIGRATIONS)?;
        Ok(Self { connection })
    }

    pub fn get<T: Value>(&self, setting: Setting<T>) -> Result<Option<T>> {
        let text: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [setting.key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(text.and_then(|text| T::from_text(&text)))
    }

    pub fn set<T: Value>(&self, setting: Setting<T>, value: &T) -> Result<()> {
        self.connection.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![setting.key, value.to_text()],
        )?;
        Ok(())
    }

    /// The saved session, a [`Session`] a window, in their order; none before the first one was
    /// saved. A window is there if it has bounds or tabs.
    pub fn session(&self) -> Result<Vec<Session>> {
        self.read_session("window", "tabs")
    }

    /// The session a start opens: the saved one, or, when that has no tab, the one a save
    /// emptied (D163). Renegade always opens with the last tabs it had.
    pub fn session_to_restore(&self) -> Result<Vec<Session>> {
        let shown = |s: &[Session]| s.iter().any(|w| !w.parked && !w.tabs.is_empty());
        let saved = self.session()?;
        if shown(&saved) {
            return Ok(saved);
        }
        let backup = self.read_session("window_backup", "tabs_backup")?;
        match shown(&backup) {
            true => Ok(backup),
            false => Ok(saved),
        }
    }

    /// A session from tables `window` and `tabs`, or their backups.
    fn read_session(&self, window: &str, tabs: &str) -> Result<Vec<Session>> {
        let mut windows: Vec<Session> = Vec::new();
        let at = |windows: &mut Vec<Session>, index: i64| -> usize {
            let index = usize::try_from(index).unwrap_or(0).min(MAX_WINDOWS);
            if windows.len() <= index {
                windows.resize_with(index + 1, Session::default);
            }
            index
        };
        let mut statement = self.connection.prepare(&format!(
            "SELECT position, x, y, width, height, maximized, screen_x, screen_y, screen_width,
                 screen_height, strip, sidebar_width, space, parked FROM {window}"
        ))?;
        let rows = statement.query_map([], |row| {
            let screen = [row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?];
            Ok((
                row.get::<_, i64>(0)?,
                WindowBounds {
                    x: row.get(1)?,
                    y: row.get(2)?,
                    width: row.get(3)?,
                    height: row.get(4)?,
                    maximized: row.get(5)?,
                    screen: screen
                        .into_iter()
                        .collect::<Option<Vec<i32>>>()
                        .and_then(|s| s.try_into().ok()),
                    strip: row.get(10)?,
                    sidebar_width: row.get(11)?,
                },
                row.get::<_, Option<i64>>(12)?,
                row.get::<_, bool>(13)?,
            ))
        })?;
        for row in rows {
            let (index, bounds, space, parked) = row?;
            let index = at(&mut windows, index);
            // A row of no size carries only the space: a window's bounds not known, or a parked
            // space.
            let sized = bounds.width > 0 && bounds.height > 0 && !parked;
            windows[index].window = sized.then_some(bounds);
            (windows[index].space, windows[index].parked) = (space, parked);
        }
        let mut statement = self.connection.prepare(&format!(
            "SELECT url, title, active, persona, parent, pinned, trail, last_viewed, group_id,
                 group_name, group_colour, window, scroll_x, scroll_y, group_folded FROM {tabs}
             ORDER BY position"
        ))?;
        let rows = statement.query_map([], |row| {
            Ok((
                SavedTab {
                    url: row.get(0)?,
                    title: row.get(1)?,
                    persona: row.get(3)?,
                    parent: row
                        .get::<_, Option<i64>>(4)?
                        .and_then(|p| usize::try_from(p).ok()),
                    pinned: row.get(5)?,
                    trail: row.get(6)?,
                    last_viewed: row.get(7)?,
                    group: match tab_group(row, 8)? {
                        Some(g) => Some(TabGroup {
                            folded: row.get(14)?,
                            ..g
                        }),
                        None => None,
                    },
                    scroll: (row.get(12)?, row.get(13)?),
                },
                row.get::<_, bool>(2)?,
                row.get::<_, i64>(11)?,
            ))
        })?;
        for row in rows {
            let (tab, is_active, window) = row?;
            let index = at(&mut windows, window);
            let window = &mut windows[index];
            if is_active {
                window.active = window.tabs.len();
            }
            window.tabs.push(tab);
        }
        // A place no window was saved at, or a parked space with no tab: nothing to keep.
        windows.retain(|w| {
            let window = w.window.is_some() || w.space.is_some();
            (window && !w.parked) || !w.tabs.is_empty()
        });
        Ok(windows)
    }

    /// The sites where the user paused Shield.
    pub fn paused_sites(&self) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT site FROM shield_site WHERE paused ORDER BY site")?;
        let sites = statement.query_map([], |row| row.get(0))?;
        Ok(sites.collect::<rusqlite::Result<_>>()?)
    }

    /// The sites where the user chose "Never for this site" for saving logins.
    pub fn never_save_sites(&self) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT site FROM vault_site WHERE never_save ORDER BY site")?;
        let sites = statement.query_map([], |row| row.get(0))?;
        Ok(sites.collect::<rusqlite::Result<_>>()?)
    }

    /// Every recipe version kept, by site, origin and version.
    pub fn recipes(&self) -> Result<Vec<StoredRecipe>> {
        let mut statement = self.connection.prepare(
            "SELECT id, site, origin, version, json, enabled FROM recipe ORDER BY site, origin, version",
        )?;
        let recipes = statement.query_map([], |row| {
            Ok(StoredRecipe {
                id: row.get(0)?,
                site: row.get(1)?,
                origin: row.get(2)?,
                version: row.get(3)?,
                json: row.get(4)?,
                enabled: row.get(5)?,
            })
        })?;
        Ok(recipes.collect::<rusqlite::Result<_>>()?)
    }

    /// The history's destinations and pages, by id.
    pub fn history(&self) -> Result<StoredHistory> {
        let mut statement = self.connection.prepare(
            "SELECT id, prefix, name, site, habit, habit_ts, visits FROM destination ORDER BY id",
        )?;
        let destinations = statement.query_map([], |row| {
            Ok(DestinationRow {
                id: row.get(0)?,
                prefix: row.get(1)?,
                name: row.get(2)?,
                site: row.get(3)?,
                habit: row.get(4)?,
                habit_ts: row.get(5)?,
                visits: row.get(6)?,
            })
        })?;
        let destinations = destinations.collect::<rusqlite::Result<_>>()?;
        let mut statement = self
            .connection
            .prepare("SELECT id, url, title, destination_id FROM url ORDER BY id")?;
        let urls = statement.query_map([], |row| {
            Ok(UrlRow {
                id: row.get(0)?,
                url: row.get(1)?,
                title: row.get(2)?,
                destination: row.get(3)?,
            })
        })?;
        let urls = urls.collect::<rusqlite::Result<_>>()?;
        let mut statement = self
            .connection
            .prepare("SELECT prefix, destination_id, score, last_ts FROM pick ORDER BY rowid")?;
        let picks = statement.query_map([], |row| {
            Ok(PickRow {
                prefix: row.get(0)?,
                destination: row.get(1)?,
                score: row.get(2)?,
                ts: row.get(3)?,
            })
        })?;
        let picks = picks.collect::<rusqlite::Result<_>>()?;
        let mut statement = self
            .connection
            .prepare("SELECT prefix, destination_id, count FROM demote ORDER BY rowid")?;
        let demotes = statement.query_map([], |row| {
            Ok(DemoteRow {
                prefix: row.get(0)?,
                destination: row.get(1)?,
                count: row.get(2)?,
            })
        })?;
        let demotes = demotes.collect::<rusqlite::Result<_>>()?;
        let mut statement = self
            .connection
            .prepare("SELECT url_id, ts, kind, dwell_ms, persona FROM visit ORDER BY ts, id")?;
        let visits = statement.query_map([], |row| {
            Ok(VisitRow {
                url: row.get(0)?,
                ts: row.get(1)?,
                kind: row.get(2)?,
                dwell_ms: row.get(3)?,
                persona: row.get(4)?,
            })
        })?;
        let visits = visits.collect::<rusqlite::Result<_>>()?;
        Ok(StoredHistory {
            destinations,
            urls,
            picks,
            demotes,
            visits,
        })
    }

    /// The visits to the pages of destination `id`, oldest first.
    pub fn visits(&self, destination: i64) -> Result<Vec<VisitRow>> {
        let mut statement = self.connection.prepare(
            "SELECT url_id, ts, kind, dwell_ms, persona FROM visit
             WHERE url_id IN (SELECT id FROM url WHERE destination_id = ?1) ORDER BY ts, id",
        )?;
        let visits = statement.query_map([destination], |row| {
            Ok(VisitRow {
                url: row.get(0)?,
                ts: row.get(1)?,
                kind: row.get(2)?,
                dwell_ms: row.get(3)?,
                persona: row.get(4)?,
            })
        })?;
        Ok(visits.collect::<rusqlite::Result<_>>()?)
    }

    /// Writes a batch of history changes, all of them or none.
    pub fn save_history(&mut self, writes: &[HistoryWrite]) -> Result<()> {
        let tx = self.connection.transaction()?;
        for write in writes {
            match write {
                HistoryWrite::Destination(d) => tx.execute(
                    "INSERT INTO destination (id, prefix, name, site, habit, habit_ts, visits)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT (id) DO UPDATE SET habit = excluded.habit,
                         habit_ts = excluded.habit_ts, visits = excluded.visits",
                    params![
                        d.id, d.prefix, d.name, d.site, d.habit, d.habit_ts, d.visits
                    ],
                )?,
                HistoryWrite::Url(u) => tx.execute(
                    "INSERT INTO url (id, url, title, destination_id) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (id) DO UPDATE SET title = excluded.title",
                    params![u.id, u.url, u.title, u.destination],
                )?,
                HistoryWrite::Visit(v) => tx.execute(
                    "INSERT INTO visit (url_id, ts, kind, dwell_ms, persona)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![v.url, v.ts, v.kind, v.dwell_ms, v.persona],
                )?,
                HistoryWrite::Forget(id) => {
                    // The pages' vectors for search by meaning go with them (D82).
                    tx.execute(
                        "DELETE FROM embedding WHERE url IN (SELECT url FROM url WHERE destination_id = ?1)",
                        [id],
                    )?;
                    tx.execute(
                        "DELETE FROM visit WHERE url_id IN (SELECT id FROM url WHERE destination_id = ?1)",
                        [id],
                    )?;
                    tx.execute("DELETE FROM url WHERE destination_id = ?1", [id])?;
                    tx.execute("DELETE FROM destination WHERE id = ?1", [id])?;
                    tx.execute(FORGET_FAVICONS, [])?
                }
                HistoryWrite::Expire(before) => {
                    tx.execute("DELETE FROM visit WHERE ts < ?1", [before])?;
                    tx.execute(
                        "DELETE FROM url WHERE id NOT IN (SELECT url_id FROM visit)",
                        [],
                    )?;
                    tx.execute(
                        "DELETE FROM embedding WHERE url NOT IN (SELECT url FROM url)",
                        [],
                    )?;
                    tx.execute(
                        "DELETE FROM destination WHERE id NOT IN (SELECT destination_id FROM url)",
                        [],
                    )?;
                    tx.execute(FORGET_FAVICONS, [])?
                }
                HistoryWrite::Pick(p) => tx.execute(
                    "INSERT INTO pick (prefix, destination_id, score, last_ts) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (prefix, destination_id) DO UPDATE SET score = excluded.score,
                         last_ts = excluded.last_ts",
                    params![p.prefix, p.destination, p.score, p.ts],
                )?,
                HistoryWrite::Demote(d) => tx.execute(
                    "INSERT INTO demote (prefix, destination_id, count) VALUES (?1, ?2, ?3)
                     ON CONFLICT (prefix, destination_id) DO UPDATE SET count = excluded.count",
                    params![d.prefix, d.destination, d.count],
                )?,
            };
        }
        tx.commit()?;
        Ok(())
    }

    /// The personas, in the order they were made.
    pub fn personas(&self) -> Result<Vec<StoredPersona>> {
        let mut statement = self.connection.prepare(
            "SELECT id, label, colour, glyph, character_json, seed, symbol FROM persona ORDER BY rowid",
        )?;
        let personas = statement.query_map([], |row| {
            Ok(StoredPersona {
                id: row.get(0)?,
                label: row.get(1)?,
                colour: row.get(2)?,
                glyph: row.get(3)?,
                character_json: row.get(4)?,
                seed: row.get(5)?,
                symbol: row.get(6)?,
            })
        })?;
        Ok(personas.collect::<rusqlite::Result<_>>()?)
    }

    /// The accounts the personas are signed in as, by persona and site.
    pub fn persona_sites(&self) -> Result<Vec<PersonaSite>> {
        let mut statement = self.connection.prepare(
            "SELECT persona, site, account, last_seen FROM persona_site ORDER BY persona, site",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(PersonaSite {
                persona: row.get(0)?,
                site: row.get(1)?,
                account: row.get(2)?,
                last_seen: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The vectors `model` made of the history's pages, by address (docs/specs/ai.md, Data).
    /// Those of other models, and of pages the history no longer has, are deleted first.
    pub fn embeddings(&self, model: &str) -> Result<Vec<(String, Vec<f32>)>> {
        self.connection.execute(
            "DELETE FROM embedding WHERE model <> ?1 OR url NOT IN (SELECT url FROM url)",
            [model],
        )?;
        let mut statement = (self.connection).prepare("SELECT url, vector FROM embedding")?;
        let rows = statement.query_map([], |row| {
            let bytes: Vec<u8> = row.get(1)?;
            let vector = (bytes.as_chunks::<4>().0.iter())
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            Ok((row.get(0)?, vector))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn save_embeddings(&mut self, model: &str, vectors: &[(String, Vec<f32>)]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for (url, vector) in vectors {
            let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
            transaction.execute(
                "INSERT INTO embedding (url, model, vector) VALUES (?1, ?2, ?3)
                 ON CONFLICT (url, model) DO UPDATE SET vector = excluded.vector",
                params![url, model, bytes],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// The bookmarks, oldest first.
    pub fn bookmarks(&self) -> Result<Vec<Bookmark>> {
        let mut statement = (self.connection)
            .prepare("SELECT id, url, title, folder, added FROM bookmark ORDER BY added, id")?;
        let rows = statement.query_map([], |row| {
            Ok(Bookmark {
                id: row.get(0)?,
                url: row.get(1)?,
                title: row.get(2)?,
                folder: row.get(3)?,
                added: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds bookmarks, or replaces those with the same id, in one transaction.
    pub fn save_bookmarks(&mut self, bookmarks: &[Bookmark]) -> Result<()> {
        let tx = self.connection.transaction()?;
        for b in bookmarks {
            tx.execute(
                "INSERT OR REPLACE INTO bookmark (id, url, title, folder, added)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![b.id, b.url, b.title, b.folder, b.added],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The sessions the user saved, oldest first.
    pub fn named_sessions(&self) -> Result<Vec<NamedSession>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, name, created, summary FROM named_session ORDER BY created, id")?;
        let sessions = statement.query_map([], |row| {
            Ok(NamedSession {
                id: row.get(0)?,
                name: row.get(1)?,
                created: row.get(2)?,
                tabs: Vec::new(),
                summary: row.get(3)?,
            })
        })?;
        let mut sessions = sessions.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut statement = self.connection.prepare(
            "SELECT url, title, persona, parent, trail, group_id, group_name, group_colour,
                 scroll_x, scroll_y
             FROM named_session_tab WHERE session_id = ?1 ORDER BY position",
        )?;
        for session in &mut sessions {
            let tabs = statement.query_map([session.id], |row| {
                Ok(SavedTab {
                    url: row.get(0)?,
                    title: row.get(1)?,
                    persona: row.get(2)?,
                    parent: row
                        .get::<_, Option<i64>>(3)?
                        .and_then(|p| usize::try_from(p).ok()),
                    trail: row.get(4)?,
                    group: tab_group(row, 5)?,
                    scroll: (row.get(8)?, row.get(9)?),
                    ..SavedTab::default()
                })
            })?;
            session.tabs = tabs.collect::<rusqlite::Result<_>>()?;
        }
        Ok(sessions)
    }

    /// Saves a session the user named, with its tabs.
    pub fn save_named_session(&mut self, session: &NamedSession) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "INSERT INTO named_session (id, name, created, summary) VALUES (?1, ?2, ?3, ?4)",
            params![session.id, session.name, session.created, session.summary],
        )?;
        for (position, tab) in session.tabs.iter().enumerate() {
            tx.execute(
                "INSERT INTO named_session_tab (session_id, position, url, title, persona, parent,
                     trail, group_id, group_name, group_colour, scroll_x, scroll_y)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    session.id,
                    position as i64,
                    tab.url,
                    tab.title,
                    tab.persona,
                    tab.parent.map(|p| p as i64),
                    tab.trail,
                    tab.group.as_ref().map(|g| g.id),
                    tab.group.as_ref().map(|g| &g.name),
                    tab.group.as_ref().map(|g| &g.colour),
                    tab.scroll.0,
                    tab.scroll.1,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The shelf, oldest first.
    pub fn shelf(&self) -> Result<Vec<ShelfItem>> {
        let mut statement = self.connection.prepare(
            "SELECT id, url, title, persona, trail, shelved_at, scroll_x, scroll_y FROM shelf
             ORDER BY shelved_at, id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(ShelfItem {
                id: row.get(0)?,
                url: row.get(1)?,
                title: row.get(2)?,
                persona: row.get(3)?,
                trail: row.get(4)?,
                shelved_at: row.get(5)?,
                scroll: (row.get(6)?, row.get(7)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_shelf(&self, write: &ShelfWrite) -> Result<()> {
        match write {
            ShelfWrite::Add(i) => self.connection.execute(
                "INSERT INTO shelf (id, url, title, persona, trail, shelved_at, scroll_x, scroll_y)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    i.id,
                    i.url,
                    i.title,
                    i.persona,
                    i.trail,
                    i.shelved_at,
                    i.scroll.0,
                    i.scroll.1
                ],
            )?,
            ShelfWrite::Remove(id) => self
                .connection
                .execute("DELETE FROM shelf WHERE id = ?1", [id])?,
            ShelfWrite::Expire(before) => self
                .connection
                .execute("DELETE FROM shelf WHERE shelved_at < ?1", [before])?,
        };
        Ok(())
    }

    /// Bounce tracking's records, by persona and site.
    /// The site icons kept: (host, PNG), in no order (D159).
    pub fn favicons(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let mut statement = self.connection.prepare("SELECT host, png FROM favicon")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn bounces(&self) -> Result<Vec<Bounce>> {
        let mut statement = self.connection.prepare(
            "SELECT persona, site, touched, bounced, origin FROM bounce ORDER BY persona, site",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Bounce {
                persona: row.get(0)?,
                site: row.get(1)?,
                touched: row.get(2)?,
                bounced: row.get(3)?,
                origin: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The sites each persona tells the truth, by persona and site.
    pub fn persona_truths(&self) -> Result<Vec<PersonaTruth>> {
        let mut statement = self
            .connection
            .prepare("SELECT persona, site, scope FROM persona_truth ORDER BY persona, site")?;
        let rows = statement.query_map([], |row| {
            Ok(PersonaTruth {
                persona: row.get(0)?,
                site: row.get(1)?,
                scope: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Saves a recipe version, and forgets the versions of its site and origin past the last
    /// [`RECIPE_VERSIONS`].
    fn save_recipe(&mut self, recipe: &StoredRecipe) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO recipe (id, site, origin, version, json, enabled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                recipe.id,
                recipe.site,
                recipe.origin,
                recipe.version,
                recipe.json,
                recipe.enabled
            ],
        )?;
        tx.execute(
            "DELETE FROM recipe WHERE site = ?1 AND origin = ?2 AND version NOT IN
                 (SELECT version FROM recipe WHERE site = ?1 AND origin = ?2 ORDER BY version DESC LIMIT ?3)",
            params![recipe.site, recipe.origin, RECIPE_VERSIONS],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces the saved session, every window of it ([`Session`] a window), all of it or
    /// nothing. A session with no tab keeps the one it replaces, if that had tabs, as the
    /// backup a start opens ([`Store::session_to_restore`], D163); one with tabs drops the backup.
    pub fn save_session(&mut self, windows: &[Session]) -> Result<()> {
        let tx = self.connection.transaction()?;
        // Only the windows count: parked spaces keep their tabs while the windows empty (D171).
        let empty = windows.iter().all(|w| w.parked || w.tabs.is_empty());
        let had_tabs = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM tabs WHERE window NOT IN
                 (SELECT position FROM window WHERE parked))",
            [],
            |r| r.get(0),
        )?;
        if !empty || had_tabs {
            tx.execute("DELETE FROM window_backup", [])?;
            tx.execute("DELETE FROM tabs_backup", [])?;
        }
        if empty && had_tabs {
            tx.execute("INSERT INTO window_backup SELECT * FROM window", [])?;
            tx.execute("INSERT INTO tabs_backup SELECT * FROM tabs", [])?;
        }
        tx.execute("DELETE FROM window", [])?;
        tx.execute("DELETE FROM tabs", [])?;
        let mut position = 0i64;
        for (index, session) in windows.iter().enumerate() {
            write_window(&tx, ("window", "tabs"), index, session, &mut position)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The recently closed windows, newest first (D167).
    pub fn closed_windows(&self) -> Result<Vec<ClosedWindow>> {
        let sessions = self.read_session("closed_window", "closed_tabs")?;
        let mut statement = self.connection.prepare(
            "SELECT window, MAX(closed_at) FROM closed_tabs GROUP BY window ORDER BY window",
        )?;
        let at: Vec<i64> =
            (statement.query_map([], |row| row.get(1))?).collect::<rusqlite::Result<_>>()?;
        // A window is kept only with its tabs, so the two lists line up.
        let closed = sessions.into_iter().zip(at);
        Ok((closed.map(|(session, closed_at)| ClosedWindow { closed_at, session })).collect())
    }

    /// Keeps a window just closed, the newest, and only the last [`CLOSED_WINDOWS`]; one with no
    /// tab is not kept.
    pub fn add_closed_window(&mut self, closed: &ClosedWindow) -> Result<()> {
        if closed.session.tabs.is_empty() {
            return Ok(());
        }
        let tx = self.connection.transaction()?;
        tx.execute("UPDATE closed_window SET position = position + 1", [])?;
        tx.execute("UPDATE closed_tabs SET window = window + 1", [])?;
        let keep = CLOSED_WINDOWS as i64 - 1;
        tx.execute("DELETE FROM closed_window WHERE position > ?1", [keep])?;
        tx.execute("DELETE FROM closed_tabs WHERE window > ?1", [keep])?;
        let mut position: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM closed_tabs",
            [],
            |r| r.get(0),
        )?;
        let tables = ("closed_window", "closed_tabs");
        write_window(&tx, tables, 0, &closed.session, &mut position)?;
        tx.execute(
            "UPDATE closed_tabs SET closed_at = ?1 WHERE window = 0",
            [closed.closed_at],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Forgets the closed window that closed at `closed_at`: it was opened again.
    pub fn remove_closed_window(&mut self, closed_at: i64) -> Result<()> {
        let tx = self.connection.transaction()?;
        let found = tx.query_row(
            "SELECT window FROM closed_tabs WHERE closed_at = ?1 LIMIT 1",
            [closed_at],
            |r| r.get::<_, i64>(0),
        );
        let index = match found {
            Ok(index) => index,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        tx.execute("DELETE FROM closed_window WHERE position = ?1", [index])?;
        tx.execute("DELETE FROM closed_tabs WHERE window = ?1", [index])?;
        tx.execute(
            "UPDATE closed_window SET position = position - 1 WHERE position > ?1",
            [index],
        )?;
        tx.execute(
            "UPDATE closed_tabs SET window = window - 1 WHERE window > ?1",
            [index],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The spaces, in their order (D171).
    pub fn spaces(&self) -> Result<Vec<Space>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, name, symbol, colour, persona FROM space ORDER BY position, id")?;
        let rows = statement.query_map([], |row| {
            Ok(Space {
                id: row.get(0)?,
                name: row.get(1)?,
                symbol: row.get(2)?,
                colour: row.get(3)?,
                persona: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Replaces the spaces, all of them, in their order. Their tabs go with the session.
    pub fn save_spaces(&mut self, spaces: &[Space]) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute("DELETE FROM space", [])?;
        for (position, space) in spaces.iter().enumerate() {
            tx.execute(
                "INSERT INTO space (id, position, name, symbol, colour, persona)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    space.id,
                    position as i64,
                    space.name,
                    space.symbol,
                    space.colour,
                    space.persona
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The downloads list, newest first, after the start's upkeep: rows begun before `before`
    /// are deleted (the files stay), and one still `in_progress` (the last run ended while it
    /// ran) is failed, since a download does not outlive the run.
    pub fn downloads(&mut self, before: i64) -> Result<Vec<DownloadRow>> {
        let tx = self.connection.transaction()?;
        tx.execute("DELETE FROM download WHERE started_at < ?1", [before])?;
        tx.execute(
            "UPDATE download SET state = 'failed' WHERE state = 'in_progress'",
            [],
        )?;
        tx.commit()?;
        let mut statement = self.connection.prepare(
            "SELECT id, url, name, path, size, mime, site, persona, started_at, ended_at, state
             FROM download ORDER BY started_at DESC, id DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(DownloadRow {
                id: row.get(0)?,
                url: row.get(1)?,
                name: row.get(2)?,
                path: row.get(3)?,
                size: row.get(4)?,
                mime: row.get(5)?,
                site: row.get(6)?,
                persona: row.get(7)?,
                started_at: row.get(8)?,
                ended_at: row.get(9)?,
                state: DownloadStatus::parse(&row.get::<_, String>(10)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_download(&self, write: &DownloadWrite) -> Result<()> {
        match write {
            DownloadWrite::Save(d) => self.connection.execute(
                "INSERT INTO download (id, url, name, path, size, mime, site, persona, started_at,
                     ended_at, state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT (id) DO UPDATE SET url = excluded.url, name = excluded.name,
                     path = excluded.path, size = excluded.size, mime = excluded.mime,
                     ended_at = excluded.ended_at, state = excluded.state",
                params![
                    d.id,
                    d.url,
                    d.name,
                    d.path,
                    d.size,
                    d.mime,
                    d.site,
                    d.persona,
                    d.started_at,
                    d.ended_at,
                    d.state.as_str()
                ],
            )?,
            DownloadWrite::Clear(before) => self.connection.execute(
                "DELETE FROM download WHERE started_at < ?1 AND state != 'in_progress'",
                [before],
            )?,
        };
        Ok(())
    }

    /// Hands the database to a thread of its own; [`Writer`] sends it the changes.
    pub fn into_writer(self) -> Writer {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("renegade-store".into())
            .spawn(move || write_loop(self, receiver))
            .ok();
        if thread.is_none() {
            error!("could not start the database writer; nothing will be saved");
        }
        Writer { sender, thread }
    }
}

/// Copies the database at `db`, if there is one, into `dir` as `renegade-<stamp>.db` (VACUUM
/// INTO: one consistent file, without the WAL), and deletes all but the newest `keep` copies
/// (D163). Run at each start, before the migrations. `stamp` orders the copies: seconds since
/// 1970.
pub fn back_up(db: &Path, dir: &Path, stamp: u64, keep: usize) -> Result<()> {
    if !db.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let copy = dir.join(format!("renegade-{stamp:012}.db"));
    if !copy.exists() {
        let connection = Connection::open(db)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
    }
    let mut copies: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            name.starts_with("renegade-") && name.ends_with(".db")
        })
        .collect();
    // The stamp is zero-padded: the names sort as the times do.
    copies.sort();
    for old in copies.iter().rev().skip(keep) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// Runs the migrations the database has not seen yet. Public for `vault.db`, which keeps its own
/// list the same way.
pub fn migrate(connection: &mut Connection, migrations: &[&str]) -> Result<()> {
    let known = migrations.len() as i64;
    let found: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if found > known {
        return Err(Error::TooNew { found, known });
    }
    for (index, sql) in migrations.iter().enumerate().skip(found as usize) {
        let tx: Transaction = connection.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

/// Writes window `index` of a session into tables `window` and `tabs` (or ones with their
/// columns), its tabs from `position` on.
fn write_window(
    tx: &rusqlite::Connection,
    (window, tabs): (&str, &str),
    index: usize,
    session: &Session,
    position: &mut i64,
) -> rusqlite::Result<()> {
    // A window with no bounds known, or a parked space, still says which space: a row of size 0.
    let bounds = session.window.filter(|_| !session.parked);
    if bounds.is_some() || session.space.is_some() {
        let w = bounds.unwrap_or_default();
        tx.execute(
            &format!(
                "INSERT INTO {window} (position, x, y, width, height, maximized, screen_x,
                     screen_y, screen_width, screen_height, strip, sidebar_width, space, parked)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)"
            ),
            params![
                index as i64,
                w.x,
                w.y,
                w.width,
                w.height,
                w.maximized,
                w.screen.map(|s| s[0]),
                w.screen.map(|s| s[1]),
                w.screen.map(|s| s[2]),
                w.screen.map(|s| s[3]),
                w.strip,
                w.sidebar_width,
                session.space,
                session.parked
            ],
        )?;
    }
    for (i, tab) in session.tabs.iter().enumerate() {
        tx.execute(
            &format!(
                "INSERT INTO {tabs} (position, url, title, active, persona, parent, pinned, trail,
                     last_viewed, group_id, group_name, group_colour, window, scroll_x,
                     scroll_y, group_folded)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                     ?16)"
            ),
            params![
                *position,
                tab.url,
                tab.title,
                i == session.active,
                tab.persona,
                tab.parent.map(|p| p as i64),
                tab.pinned,
                tab.trail,
                tab.last_viewed,
                tab.group.as_ref().map(|g| g.id),
                tab.group.as_ref().map(|g| &g.name),
                tab.group.as_ref().map(|g| &g.colour),
                index as i64,
                tab.scroll.0,
                tab.scroll.1,
                tab.group.as_ref().is_some_and(|g| g.folded)
            ],
        )?;
        *position += 1;
    }
    Ok(())
}

/// How long a session change waits before it is written. Changes that come meanwhile ride
/// along; a kill loses at most this much.
const SESSION_DELAY: Duration = Duration::from_millis(500);

enum Job {
    Session(Vec<Session>),
    Setting {
        key: &'static str,
        text: String,
    },
    Paused {
        site: String,
        paused: bool,
    },
    NeverSave {
        site: String,
        never: bool,
    },
    SaveRecipe(StoredRecipe),
    RecipeEnabled {
        id: String,
        enabled: bool,
    },
    DeleteRecipe(String),
    History(Vec<HistoryWrite>),
    SavePersona(StoredPersona),
    SavePersonaSite(PersonaSite),
    Shelf(ShelfWrite),
    Download(DownloadWrite),
    AddClosedWindow(ClosedWindow),
    SaveSpaces(Vec<Space>),
    /// A closed window opened again: when it closed.
    RemoveClosedWindow(i64),
    /// A persona's truth mode on a site: on with a scope, or off (`None`).
    SaveTruth(String, String, Option<String>),
    SaveNamedSession(NamedSession),
    DeleteNamedSession(i64),
    /// A saved session's summary: (id, summary).
    SummariseSession(i64, String),
    SaveBookmarks(Vec<Bookmark>),
    DeleteBookmark(i64),
    SaveBounce(Bounce),
    /// A site icon: (host, site, PNG).
    SaveFavicon(String, String, Vec<u8>),
    /// Vectors of pages, for one model.
    SaveEmbeddings(String, Vec<(String, Vec<f32>)>),
    Flush(Sender<()>),
}

/// Sends changes to the writer thread. Never blocks, except [`flush`](Self::flush). Dropping it
/// writes what is pending and stops the thread.
pub struct Writer {
    sender: Sender<Job>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    /// Saves `session` (a [`Session`] a window) soon, replacing any session not written yet.
    pub fn save_session(&self, session: Vec<Session>) {
        let _ = self.sender.send(Job::Session(session));
    }

    /// Saves a setting without the session's delay: the writer thread commits it as soon as it
    /// gets there, so it is on disk a moment after this returns, or once [`flush`](Self::flush)
    /// returns. Callers keep the value they set in memory; settings are read back from disk only
    /// at start.
    pub fn set<T: Value>(&self, setting: Setting<T>, value: &T) {
        let _ = self.sender.send(Job::Setting {
            key: setting.key,
            text: value.to_text(),
        });
    }

    /// Saves whether Shield is paused on `site`, like [`set`](Self::set): soon, without the
    /// session's delay.
    pub fn set_paused(&self, site: &str, paused: bool) {
        let _ = self.sender.send(Job::Paused {
            site: site.to_owned(),
            paused,
        });
    }

    /// Saves whether logins are never offered for saving on `site`, like [`set`](Self::set).
    pub fn set_never_save(&self, site: &str, never: bool) {
        let _ = self.sender.send(Job::NeverSave {
            site: site.to_owned(),
            never,
        });
    }

    /// Saves a recipe version, like [`set`](Self::set); the oldest past the last five of its
    /// site and origin are forgotten.
    pub fn save_recipe(&self, recipe: StoredRecipe) {
        let _ = self.sender.send(Job::SaveRecipe(recipe));
    }

    /// Switches a recipe version on or off, like [`set`](Self::set).
    pub fn set_recipe_enabled(&self, id: &str, enabled: bool) {
        let _ = self.sender.send(Job::RecipeEnabled {
            id: id.to_owned(),
            enabled,
        });
    }

    /// Deletes a recipe version, like [`set`](Self::set).
    pub fn delete_recipe(&self, id: &str) {
        let _ = self.sender.send(Job::DeleteRecipe(id.to_owned()));
    }

    /// Writes a batch of history changes in one transaction, like [`set`](Self::set).
    pub fn save_history(&self, writes: Vec<HistoryWrite>) {
        let _ = self.sender.send(Job::History(writes));
    }

    /// Saves a persona, new or changed, like [`set`](Self::set).
    pub fn save_persona(&self, persona: StoredPersona) {
        let _ = self.sender.send(Job::SavePersona(persona));
    }

    /// Saves the account a persona is signed in as on a site, like [`set`](Self::set).
    pub fn save_persona_site(&self, row: PersonaSite) {
        let _ = self.sender.send(Job::SavePersonaSite(row));
    }

    /// Saves a session the user named, like [`set`](Self::set).
    pub fn save_named_session(&self, session: NamedSession) {
        let _ = self.sender.send(Job::SaveNamedSession(session));
    }

    /// Adds or replaces bookmarks, like [`set`](Self::set).
    pub fn save_bookmarks(&self, bookmarks: Vec<Bookmark>) {
        let _ = self.sender.send(Job::SaveBookmarks(bookmarks));
    }

    /// Keeps the vectors of pages (their addresses) that `model` made, replacing older ones.
    pub fn save_embeddings(&self, model: &str, vectors: Vec<(String, Vec<f32>)>) {
        let _ = self
            .sender
            .send(Job::SaveEmbeddings(model.to_owned(), vectors));
    }

    /// Deletes a bookmark.
    pub fn delete_bookmark(&self, id: i64) {
        let _ = self.sender.send(Job::DeleteBookmark(id));
    }

    /// Deletes a session the user named, with its tabs.
    pub fn delete_named_session(&self, id: i64) {
        let _ = self.sender.send(Job::DeleteNamedSession(id));
    }

    /// Keeps a saved session's summary, like [`set`](Self::set).
    pub fn summarise_session(&self, id: i64, summary: &str) {
        let _ = self
            .sender
            .send(Job::SummariseSession(id, summary.to_owned()));
    }

    /// Changes the shelf, like [`set`](Self::set).
    pub fn save_shelf(&self, write: ShelfWrite) {
        let _ = self.sender.send(Job::Shelf(write));
    }

    /// Changes the downloads list, like [`set`](Self::set).
    pub fn save_download(&self, write: DownloadWrite) {
        let _ = self.sender.send(Job::Download(write));
    }

    /// Keeps a closed window, like [`set`](Self::set).
    pub fn add_closed_window(&self, closed: ClosedWindow) {
        let _ = self.sender.send(Job::AddClosedWindow(closed));
    }

    /// Replaces the spaces (D171), like [`set`](Self::set).
    pub fn save_spaces(&self, spaces: Vec<Space>) {
        let _ = self.sender.send(Job::SaveSpaces(spaces));
    }

    /// Forgets the closed window that closed at `closed_at`, like [`set`](Self::set).
    pub fn remove_closed_window(&self, closed_at: i64) {
        let _ = self.sender.send(Job::RemoveClosedWindow(closed_at));
    }

    /// Saves a site's bounce record, like [`set`](Self::set).
    /// Keeps `host`'s icon (PNG), part of `site`'s history, like [`set`](Self::set).
    pub fn save_favicon(&self, host: &str, site: &str, png: Vec<u8>) {
        let _ = self
            .sender
            .send(Job::SaveFavicon(host.to_owned(), site.to_owned(), png));
    }

    pub fn save_bounce(&self, row: Bounce) {
        let _ = self.sender.send(Job::SaveBounce(row));
    }

    /// Sets a persona's truth mode on a site (`scope` `None`: off), like [`set`](Self::set).
    pub fn save_truth(&self, persona: &str, site: &str, scope: Option<&str>) {
        let job = Job::SaveTruth(persona.into(), site.into(), scope.map(Into::into));
        let _ = self.sender.send(job);
    }

    /// Waits until everything sent so far is written.
    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.sender.send(Job::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Closing the channel tells the thread to write what is pending and stop.
        let (sender, _) = mpsc::channel();
        drop(std::mem::replace(&mut self.sender, sender));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn write_loop(mut store: Store, jobs: Receiver<Job>) {
    let mut pending: Option<Vec<Session>> = None;
    let mut due: Option<Instant> = None;
    let write = |store: &mut Store, pending: &mut Option<Vec<Session>>| {
        if let Some(session) = pending.take()
            && let Err(e) = store.save_session(&session)
        {
            error!("could not save the session: {e}");
        }
    };
    loop {
        let job = match due {
            Some(due) => jobs.recv_timeout(due.saturating_duration_since(Instant::now())),
            None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match job {
            Ok(Job::Session(session)) => {
                pending = Some(session);
                // The first change sets the time: a steady stream of changes (a title that keeps
                // changing) still gets written every SESSION_DELAY.
                due.get_or_insert_with(|| Instant::now() + SESSION_DELAY);
            }
            Ok(Job::Setting { key, text }) => {
                let result = store.connection.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                    params![key, text],
                );
                if let Err(e) = result {
                    error!("could not save setting {key}: {e}");
                }
            }
            Ok(Job::Paused { site, paused }) => {
                let result = store.connection.execute(
                    "INSERT INTO shield_site (site, paused) VALUES (?1, ?2)
                     ON CONFLICT (site) DO UPDATE SET paused = excluded.paused",
                    params![site, paused],
                );
                if let Err(e) = result {
                    error!("could not save Shield's pause on a site: {e}");
                }
            }
            Ok(Job::NeverSave { site, never }) => {
                let result = store.connection.execute(
                    "INSERT INTO vault_site (site, never_save) VALUES (?1, ?2)
                     ON CONFLICT (site) DO UPDATE SET never_save = excluded.never_save",
                    params![site, never],
                );
                if let Err(e) = result {
                    error!("could not save \"never for this site\": {e}");
                }
            }
            Ok(Job::SaveRecipe(recipe)) => {
                if let Err(e) = store.save_recipe(&recipe) {
                    error!("could not save a recipe: {e}");
                }
            }
            Ok(Job::RecipeEnabled { id, enabled }) => {
                let result = store.connection.execute(
                    "UPDATE recipe SET enabled = ?2 WHERE id = ?1",
                    params![id, enabled],
                );
                if let Err(e) = result {
                    error!("could not switch a recipe: {e}");
                }
            }
            Ok(Job::DeleteRecipe(id)) => {
                if let Err(e) = store
                    .connection
                    .execute("DELETE FROM recipe WHERE id = ?1", [id])
                {
                    error!("could not delete a recipe: {e}");
                }
            }
            Ok(Job::History(writes)) => {
                if let Err(e) = store.save_history(&writes) {
                    error!("could not save the history: {e}");
                }
            }
            Ok(Job::SavePersona(p)) => {
                let result = store.connection.execute(
                    "INSERT INTO persona (id, label, colour, glyph, character_json, seed, symbol)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT (id) DO UPDATE SET label = excluded.label, colour = excluded.colour,
                         glyph = excluded.glyph, character_json = excluded.character_json,
                         seed = excluded.seed, symbol = excluded.symbol",
                    params![p.id, p.label, p.colour, p.glyph, p.character_json, p.seed, p.symbol],
                );
                if let Err(e) = result {
                    error!("could not save a persona: {e}");
                }
            }
            Ok(Job::SavePersonaSite(row)) => {
                let result = store.connection.execute(
                    "INSERT INTO persona_site (persona, site, account, last_seen) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (persona, site) DO UPDATE SET account = excluded.account,
                         last_seen = excluded.last_seen",
                    params![row.persona, row.site, row.account, row.last_seen],
                );
                if let Err(e) = result {
                    error!("could not save a persona's account: {e}");
                }
            }
            Ok(Job::SaveNamedSession(session)) => {
                if let Err(e) = store.save_named_session(&session) {
                    error!("could not save a session: {e}");
                }
            }
            Ok(Job::SaveBookmarks(bookmarks)) => {
                if let Err(e) = store.save_bookmarks(&bookmarks) {
                    error!("could not save bookmarks: {e}");
                }
            }
            Ok(Job::SaveEmbeddings(model, vectors)) => {
                if let Err(e) = store.save_embeddings(&model, &vectors) {
                    error!("could not save page vectors: {e}");
                }
            }
            Ok(Job::DeleteBookmark(id)) => {
                let result = (store.connection).execute("DELETE FROM bookmark WHERE id = ?1", [id]);
                if let Err(e) = result {
                    error!("could not delete a bookmark: {e}");
                }
            }
            Ok(Job::DeleteNamedSession(id)) => {
                let result =
                    (store.connection).execute("DELETE FROM named_session WHERE id = ?1", [id]);
                if let Err(e) = result {
                    error!("could not delete a session: {e}");
                }
            }
            Ok(Job::SummariseSession(id, summary)) => {
                let result = (store.connection).execute(
                    "UPDATE named_session SET summary = ?2 WHERE id = ?1",
                    params![id, summary],
                );
                if let Err(e) = result {
                    error!("could not keep a session's summary: {e}");
                }
            }
            Ok(Job::Shelf(write)) => {
                if let Err(e) = store.save_shelf(&write) {
                    error!("could not change the shelf: {e}");
                }
            }
            Ok(Job::Download(write)) => {
                if let Err(e) = store.save_download(&write) {
                    error!("could not change the downloads list: {e}");
                }
            }
            Ok(Job::SaveSpaces(spaces)) => {
                if let Err(e) = store.save_spaces(&spaces) {
                    error!("could not save the spaces: {e}");
                }
            }
            Ok(Job::AddClosedWindow(closed)) => {
                if let Err(e) = store.add_closed_window(&closed) {
                    error!("could not keep the closed window: {e}");
                }
            }
            Ok(Job::RemoveClosedWindow(closed_at)) => {
                if let Err(e) = store.remove_closed_window(closed_at) {
                    error!("could not forget the closed window: {e}");
                }
            }
            Ok(Job::SaveBounce(row)) => {
                let result = store.connection.execute(
                    "INSERT INTO bounce (persona, site, touched, bounced, origin)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (persona, site) DO UPDATE SET touched = excluded.touched,
                         bounced = excluded.bounced, origin = excluded.origin",
                    params![row.persona, row.site, row.touched, row.bounced, row.origin],
                );
                if let Err(e) = result {
                    error!("could not save a bounce record: {e}");
                }
            }
            Ok(Job::SaveFavicon(host, site, png)) => {
                let result = store.connection.execute(
                    "INSERT INTO favicon (host, site, png) VALUES (?1, ?2, ?3)
                     ON CONFLICT (host) DO UPDATE SET site = excluded.site, png = excluded.png",
                    params![host, site, png],
                );
                if let Err(e) = result {
                    error!("could not save a site icon: {e}");
                }
            }
            Ok(Job::SaveTruth(persona, site, scope)) => {
                let result = match scope {
                    Some(scope) => store.connection.execute(
                        "INSERT INTO persona_truth (persona, site, scope) VALUES (?1, ?2, ?3)
                         ON CONFLICT (persona, site) DO UPDATE SET scope = excluded.scope",
                        params![persona, site, scope],
                    ),
                    None => store.connection.execute(
                        "DELETE FROM persona_truth WHERE persona = ?1 AND site = ?2",
                        params![persona, site],
                    ),
                };
                if let Err(e) = result {
                    error!("could not save a persona's truth mode: {e}");
                }
            }
            Ok(Job::Flush(done)) => {
                write(&mut store, &mut pending);
                due = None;
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => {
                write(&mut store, &mut pending);
                due = None;
            }
            Err(RecvTimeoutError::Disconnected) => {
                write(&mut store, &mut pending);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_vectors_are_kept_for_the_history_and_one_model() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .connection
            .execute_batch(
                "INSERT INTO destination VALUES (1, 'a.example', 'a', 'a.example', 0, 0, 0);
                 INSERT INTO url VALUES (1, 'https://a.example/', 'A', 1);
                 INSERT INTO url VALUES (2, 'https://a.example/b', 'B', 1);",
            )
            .unwrap();
        let rows = vec![
            ("https://a.example/".to_owned(), vec![0.5, -1.25]),
            ("https://a.example/b".to_owned(), vec![1.0, 0.0]),
            ("https://gone.example/".to_owned(), vec![1.0, 1.0]),
        ];
        store.save_embeddings("m1", &rows).unwrap();
        store
            .save_embeddings("m1", &[("https://a.example/b".to_owned(), vec![0.0, 2.0])])
            .unwrap();
        store.save_embeddings("m2", &rows[..1]).unwrap();
        let mut kept = store.embeddings("m1").unwrap();
        kept.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            kept,
            [
                ("https://a.example/".to_owned(), vec![0.5, -1.25]),
                ("https://a.example/b".to_owned(), vec![0.0, 2.0]),
            ]
        );
        // The other model's vectors, and those of pages the history lacks, are gone.
        assert!(store.embeddings("m2").unwrap().is_empty());
        // Forgetting a place, or an expiry that leaves a page no visit, deletes its vectors
        // in the same write.
        store.save_embeddings("m2", &rows[..2]).unwrap();
        (store.connection)
            .execute_batch("INSERT INTO visit VALUES (1, 2, 5000, 'typed', 1000, 'p');")
            .unwrap();
        store.save_history(&[HistoryWrite::Expire(4_000)]).unwrap();
        let count = |store: &Store| -> i64 {
            (store.connection)
                .query_row("SELECT count(*) FROM embedding", [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(count(&store), 1);
        store.save_history(&[HistoryWrite::Forget(1)]).unwrap();
        assert_eq!(count(&store), 0);
    }

    const NAME: Setting<String> = Setting::new("test.name");
    const FLAG: Setting<bool> = Setting::new("test.flag");

    /// A database file of its own in the temp directory, removed when dropped.
    struct TempDb(std::path::PathBuf);

    impl TempDb {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("renegade-store-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> std::path::PathBuf {
            self.0.join("renegade.db")
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn session(urls: &[&str], active: usize) -> Session {
        Session {
            window: Some(WindowBounds {
                x: 10,
                y: 20,
                width: 1200,
                height: 800,
                maximized: false,
                // Each window's layout goes with it, into the backup too (D165).
                screen: Some([0, 0, 1920, 1080]),
                strip: Some(false),
                sidebar_width: Some(260),
            }),
            tabs: urls
                .iter()
                .map(|url| SavedTab {
                    url: url.to_string(),
                    title: format!("title of {url}"),
                    persona: format!("persona-of-{}", url.len()),
                    ..SavedTab::default()
                })
                .collect(),
            active,
            ..Session::default()
        }
    }

    #[test]
    fn spaces_are_kept_in_order_and_replaced() {
        let mut store = Store::open_in_memory().unwrap();
        assert!(store.spaces().unwrap().is_empty());
        let space = |id: i64, persona: Option<&str>| Space {
            id,
            name: format!("space {id}"),
            symbol: "🦊".into(),
            colour: "teal".into(),
            persona: persona.map(str::to_owned),
        };
        let spaces = [space(7, None), space(2, Some("p1")), space(5, None)];
        store.save_spaces(&spaces).unwrap();
        assert_eq!(store.spaces().unwrap(), spaces);
        store.save_spaces(&spaces[1..]).unwrap();
        assert_eq!(store.spaces().unwrap(), spaces[1..]);
    }

    #[test]
    fn parked_spaces_come_back_with_their_tabs_beside_the_windows() {
        // D171: each window says its space; a parked space is its tabs, with no window.
        let mut store = Store::open_in_memory().unwrap();
        let shown = Session {
            space: Some(1),
            ..session(&["a", "b"], 1)
        };
        let no_bounds = Session {
            window: None,
            space: Some(3),
            ..session(&["c"], 0)
        };
        let parked = Session {
            window: None,
            space: Some(2),
            parked: true,
            ..session(&["d", "e"], 1)
        };
        let empty = Session {
            window: None,
            space: Some(4),
            parked: true,
            ..session(&[], 0)
        };
        let all = [shown.clone(), no_bounds.clone(), parked.clone(), empty];
        store.save_session(&all).unwrap();
        assert_eq!(
            store.session().unwrap(),
            [shown.clone(), no_bounds, parked.clone()]
        );
        // The windows emptied while a parked space has tabs: the windows' tabs are the backup.
        let emptied = Session {
            tabs: Vec::new(),
            ..shown.clone()
        };
        store.save_session(&[emptied, parked.clone()]).unwrap();
        let restored = store.session_to_restore().unwrap();
        assert_eq!(restored[0], shown);
        assert!(restored.contains(&parked));
    }

    #[test]
    fn migrations_run_once_and_refuse_a_newer_database() {
        let db = TempDb::new("migrations");
        drop(Store::open(&db.path()).unwrap());
        let mut connection = Connection::open(db.path()).unwrap();
        let version = |c: &Connection| -> i64 {
            c.pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap()
        };
        assert_eq!(version(&connection), MIGRATIONS.len() as i64);
        let mode: String = connection
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        // A later migration runs on top of the others, once.
        let known = MIGRATIONS.len() as i64;
        let more = [MIGRATIONS, &["CREATE TABLE later (x INTEGER) STRICT;"]].concat();
        migrate(&mut connection, &more).unwrap();
        migrate(&mut connection, &more).unwrap();
        assert_eq!(version(&connection), known + 1);
        // A broken migration leaves the database as it was.
        let broken = [&more[..], &["CREATE TABLE half (x INTEGER); NOT SQL;"]].concat();
        assert!(migrate(&mut connection, &broken).is_err());
        assert_eq!(version(&connection), known + 1);
        let half: i64 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = 'half'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(half, 0);
        drop(connection);
        assert!(matches!(
            Store::open(&db.path()),
            Err(Error::TooNew { found, known: k }) if found == known + 1 && k == known
        ));
    }

    #[test]
    fn settings_round_trip_with_their_types() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.get(NAME).unwrap(), None);
        store.set(NAME, &"duck".to_string()).unwrap();
        store.set(NAME, &"mojeek".to_string()).unwrap();
        store.set(FLAG, &true).unwrap();
        assert_eq!(store.get(NAME).unwrap().as_deref(), Some("mojeek"));
        assert_eq!(store.get(FLAG).unwrap(), Some(true));
        // A value of the wrong type reads as unset, not as an error.
        store
            .set(Setting::<String>::new("test.flag"), &"maybe".into())
            .unwrap();
        assert_eq!(store.get(FLAG).unwrap(), None);
    }

    #[test]
    fn sessions_round_trip_and_replace_each_other() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.session().unwrap(), []);
        let first = [session(&["a", "b", "c"], 2)];
        store.save_session(&first).unwrap();
        assert_eq!(store.session().unwrap(), first);
        let second = [session(&["x"], 0)];
        store.save_session(&second).unwrap();
        assert_eq!(store.session().unwrap(), second);
        // A window with bounds and no tabs (all closed, or all a burner's) still comes back.
        let empty = Session {
            tabs: Vec::new(),
            ..session(&[], 0)
        };
        store.save_session(std::slice::from_ref(&empty)).unwrap();
        assert_eq!(store.session().unwrap(), [empty]);
    }

    #[test]
    fn a_save_that_empties_the_session_keeps_it_for_the_next_start() {
        // D163: the next start opens the tabs a save emptied, however it was emptied.
        let mut store = Store::open_in_memory().unwrap();
        let windows = [session(&["a", "b"], 1), session(&["c"], 0)];
        store.save_session(&windows).unwrap();
        let empty = Session {
            tabs: Vec::new(),
            ..session(&[], 0)
        };
        store.save_session(std::slice::from_ref(&empty)).unwrap();
        // A second empty save keeps the tabs, not the empty one.
        store.save_session(std::slice::from_ref(&empty)).unwrap();
        assert_eq!(store.session().unwrap(), std::slice::from_ref(&empty));
        assert_eq!(store.session_to_restore().unwrap(), windows);
        // Tabs saved again: those are the session, and the backup goes.
        let later = [session(&["x"], 0)];
        store.save_session(&later).unwrap();
        assert_eq!(store.session_to_restore().unwrap(), later);
        store.save_session(&[]).unwrap();
        assert_eq!(store.session_to_restore().unwrap(), later);
        // No backup and no tabs: the session as saved.
        store.save_session(&later).unwrap();
        store.connection.execute("DELETE FROM tabs", []).unwrap();
        assert!(store.session_to_restore().unwrap()[0].tabs.is_empty());
    }

    #[test]
    fn the_backup_tables_have_the_session_tables_columns() {
        // A migration that adds a column to `tabs` or `window` must add it to the backup too.
        let store = Store::open_in_memory().unwrap();
        let columns = |table: &str| -> Vec<String> {
            let sql = format!("SELECT name FROM pragma_table_info('{table}')");
            let mut statement = store.connection.prepare(&sql).unwrap();
            let names = statement.query_map([], |r| r.get(0)).unwrap();
            names.collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(columns("tabs"), columns("tabs_backup"));
        assert_eq!(columns("window"), columns("window_backup"));
        assert_eq!(columns("window"), columns("closed_window"));
    }

    #[test]
    fn each_start_copies_the_database_and_keeps_the_last_three() {
        let db = TempDb::new("backup");
        let dir = db.0.join("backups");
        // No database yet: nothing to copy.
        back_up(&db.path(), &dir, 1, 3).unwrap();
        assert!(!dir.exists());
        let mut store = Store::open(&db.path()).unwrap();
        store.save_session(&[session(&["a"], 0)]).unwrap();
        for stamp in 1..=5 {
            back_up(&db.path(), &dir, stamp, 3).unwrap();
        }
        let mut names: Vec<String> = (std::fs::read_dir(&dir).unwrap())
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let kept = [
            "renegade-000000000003.db",
            "renegade-000000000004.db",
            "renegade-000000000005.db",
        ];
        assert_eq!(names, kept);
        // A copy opens as a database of its own, with the session in it, while the original is
        // still open.
        let copy = Store::open(&dir.join(kept[2])).unwrap();
        assert_eq!(copy.session().unwrap()[0].tabs[0].url, "a");
    }

    #[test]
    fn every_window_comes_back_with_its_own_tabs_and_place() {
        let mut store = Store::open_in_memory().unwrap();
        let mut second = session(&["c", "d", "e"], 2);
        second.window = Some(WindowBounds {
            x: 900,
            maximized: true,
            screen: Some([1920, 0, 2560, 1440]),
            strip: Some(true),
            sidebar_width: Some(320),
            ..second.window.unwrap()
        });
        second.tabs[1].parent = Some(0);
        second.tabs[2].scroll = (-40, 1800);
        // A window never placed (no bounds) keeps its place among the others.
        let third = Session {
            window: None,
            ..session(&["f"], 0)
        };
        let windows = [session(&["a", "b"], 1), second, third];
        store.save_session(&windows).unwrap();
        assert_eq!(store.session().unwrap(), windows);
    }

    #[test]
    fn the_one_window_saved_before_several_comes_back_as_the_first() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection, &MIGRATIONS[..20]).unwrap();
        connection
            .execute_batch(
                "INSERT INTO window (id, x, y, width, height, maximized) VALUES (1, 5, 6, 700, 500, 1);
                 INSERT INTO tabs (position, url, title, active) VALUES (0, 'a', 'A', 0), (1, 'b', 'B', 1);",
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let store = Store { connection };
        let windows = store.session().unwrap();
        assert_eq!(windows.len(), 1);
        let bounds = (5, 6, 700, 500, true);
        let w = windows[0].window.unwrap();
        assert_eq!((w.x, w.y, w.width, w.height, w.maximized), bounds);
        assert_eq!((windows[0].tabs.len(), windows[0].active), (2, 1));
    }

    #[test]
    fn a_persona_kept_before_symbols_keeps_everything_and_has_none() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection, &MIGRATIONS[..24]).unwrap();
        connection
            .execute(
                "INSERT INTO persona (id, label, colour, glyph, character_json, seed)
                 VALUES ('tabs', 'Work', '#4c9aff', 'W', '{}', ?1)",
                params![vec![7u8; 32]],
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let kept = Store { connection }.personas().unwrap();
        assert_eq!((kept[0].label.as_str(), kept[0].seed.len()), ("Work", 32));
        assert_eq!(kept[0].symbol, "");
    }

    #[test]
    fn paused_sites_are_saved_and_unpaused() {
        let db = TempDb::new("paused");
        let writer = Store::open(&db.path()).unwrap().into_writer();
        writer.set_paused("b.example", true);
        writer.set_paused("a.example", true);
        writer.set_paused("c.example", true);
        writer.set_paused("c.example", false);
        writer.flush();
        let reader = Store::open(&db.path()).unwrap();
        assert_eq!(reader.paused_sites().unwrap(), ["a.example", "b.example"]);
    }

    #[test]
    fn never_save_sites_are_saved_and_taken_back() {
        let db = TempDb::new("never-save");
        let writer = Store::open(&db.path()).unwrap().into_writer();
        writer.set_never_save("b.example", true);
        writer.set_never_save("a.example", true);
        writer.set_never_save("b.example", false);
        writer.flush();
        let reader = Store::open(&db.path()).unwrap();
        assert_eq!(reader.never_save_sites().unwrap(), ["a.example"]);
    }

    #[test]
    fn recipes_keep_five_versions_per_site_and_origin() {
        let db = TempDb::new("recipes");
        let writer = Store::open(&db.path()).unwrap().into_writer();
        let recipe = |origin: &str, version: u32| StoredRecipe {
            id: format!("{origin}:a.example:{version}"),
            site: "a.example".into(),
            origin: origin.into(),
            version,
            json: "{}".into(),
            enabled: true,
        };
        for version in 1..=7 {
            writer.save_recipe(recipe("user", version));
        }
        writer.save_recipe(recipe("auto", 1));
        writer.set_recipe_enabled("user:a.example:7", false);
        writer.delete_recipe("user:a.example:3");
        writer.flush();
        let stored = Store::open(&db.path()).unwrap().recipes().unwrap();
        let ids: Vec<&str> = stored.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "auto:a.example:1",
                "user:a.example:4",
                "user:a.example:5",
                "user:a.example:6",
                "user:a.example:7"
            ]
        );
        assert!(!stored[4].enabled && stored[3].enabled);
    }

    #[test]
    fn history_rows_are_written_in_one_batch_and_updated_in_place() {
        let db = TempDb::new("history");
        let writer = Store::open(&db.path()).unwrap().into_writer();
        let mut destination = DestinationRow {
            id: 1,
            prefix: "git.example/someone/diskvibe".into(),
            name: "diskvibe".into(),
            site: "git.example".into(),
            habit: 1.5,
            habit_ts: 1_000,
            visits: 1,
        };
        let mut url = UrlRow {
            id: 7,
            url: "https://git.example/someone/diskvibe/issues".into(),
            title: "Issues".into(),
            destination: 1,
        };
        let visit = |ts| VisitRow {
            url: 7,
            ts,
            kind: "link".into(),
            dwell_ms: 40_000,
            persona: "work".into(),
        };
        writer.save_history(vec![
            HistoryWrite::Destination(destination.clone()),
            HistoryWrite::Url(url.clone()),
            HistoryWrite::Visit(visit(900)),
        ]);
        destination.habit = 2.5;
        destination.habit_ts = 2_000;
        destination.visits = 2;
        url.title = "Issues · diskvibe".into();
        writer.save_history(vec![
            HistoryWrite::Destination(destination.clone()),
            HistoryWrite::Url(url.clone()),
            HistoryWrite::Visit(visit(1_900)),
        ]);
        // A batch that breaks a rule (a page in no destination) leaves nothing behind.
        writer.save_history(vec![
            HistoryWrite::Visit(visit(3_000)),
            HistoryWrite::Url(UrlRow {
                id: 8,
                destination: 99,
                ..url.clone()
            }),
        ]);
        let pick = |score| PickRow {
            prefix: "di".into(),
            destination: 1,
            score,
            ts: 2_000,
        };
        let demote = |count| DemoteRow {
            prefix: "di".into(),
            destination: 1,
            count,
        };
        writer.save_history(vec![
            HistoryWrite::Pick(pick(1.0)),
            HistoryWrite::Demote(demote(1)),
        ]);
        writer.save_history(vec![
            HistoryWrite::Pick(pick(2.0)),
            HistoryWrite::Demote(demote(2)),
        ]);
        writer.flush();
        let reader = Store::open(&db.path()).unwrap();
        let history = reader.history().unwrap();
        assert_eq!(history.destinations, [destination.clone()]);
        assert_eq!(history.urls, [url.clone()]);
        assert_eq!(history.visits, [visit(900), visit(1_900)]);
        assert_eq!(reader.visits(1).unwrap(), [visit(900), visit(1_900)]);
        // Expiry deletes the older visits for good, then the pages and destinations left empty.
        let other = DestinationRow {
            id: 2,
            prefix: "news.example".into(),
            ..destination.clone()
        };
        let old = UrlRow {
            id: 9,
            url: "https://news.example/".into(),
            destination: 2,
            ..url.clone()
        };
        writer.save_history(vec![
            HistoryWrite::Destination(other),
            HistoryWrite::Url(old),
            HistoryWrite::Visit(VisitRow {
                url: 9,
                ..visit(500)
            }),
            HistoryWrite::Expire(1_000),
        ]);
        writer.flush();
        let history = reader.history().unwrap();
        assert_eq!(history.destinations, [destination]);
        assert_eq!(history.urls, [url]);
        assert_eq!(history.visits, [visit(1_900)]);
        assert_eq!(history.picks, [pick(2.0)]);
        assert_eq!(history.demotes, [demote(2)]);
        assert_eq!(reader.visits(1).unwrap(), [visit(1_900)]);
        // Site icons are kept by host, the newest one each (D159).
        writer.save_favicon("git.example", "git.example", vec![1]);
        writer.save_favicon("git.example", "git.example", vec![2]);
        writer.save_favicon("other.example", "other.example", vec![3]);
        writer.save_favicon("open.example", "open.example", vec![4]);
        writer.save_session(vec![session(&["https://open.example/page"], 0)]);
        writer.flush();
        let mut icons = reader.favicons().unwrap();
        icons.sort();
        assert_eq!(icons[0], ("git.example".into(), vec![2]));
        assert_eq!(icons.len(), 3);
        // Forgetting the destination takes its pages and visits with it, and every icon whose
        // site has no history left and that no kept tab shows.
        writer.save_history(vec![HistoryWrite::Forget(1)]);
        writer.flush();
        let history = reader.history().unwrap();
        assert!(history.destinations.is_empty() && history.urls.is_empty());
        assert_eq!(
            reader.favicons().unwrap(),
            [("open.example".into(), vec![4])]
        );
        assert!(reader.visits(1).unwrap().is_empty());
        // A destination deleted (history retention, Forget site) takes its picks with it.
        let sql = "DELETE FROM visit; DELETE FROM url; DELETE FROM destination;";
        reader.connection.execute_batch(sql).unwrap();
        let history = reader.history().unwrap();
        assert!(history.picks.is_empty() && history.demotes.is_empty());
    }

    #[test]
    fn the_tabs_tree_comes_back() {
        let mut store = Store::open_in_memory().unwrap();
        let mut saved = session(&["root", "child", "pinned"], 1);
        saved.tabs[0].trail = Some("trip".into());
        saved.tabs[1].parent = Some(0);
        saved.tabs[2].pinned = true;
        saved.tabs[2].last_viewed = 1_700_000_000_000;
        let group = TabGroup {
            id: 4,
            name: "trip".into(),
            colour: "red".into(),
            folded: true,
        };
        saved.tabs[0].group = Some(group.clone());
        saved.tabs[1].group = Some(group);
        store.save_session(std::slice::from_ref(&saved)).unwrap();
        assert_eq!(store.session().unwrap(), [saved]);
    }

    #[test]
    fn tabs_saved_before_personas_come_back_as_the_first_persona() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection, &MIGRATIONS[..5]).unwrap();
        connection
            .execute(
                "INSERT INTO tabs (position, url, title, active) VALUES (0, 'a', 'A', 1)",
                [],
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let store = Store { connection };
        assert_eq!(store.session().unwrap()[0].tabs[0].persona, "tabs");
    }

    #[test]
    fn a_personas_account_on_a_site_is_kept_and_replaced() {
        let db = TempDb::new("persona-site");
        let row = |account: &str, last_seen| PersonaSite {
            persona: "tabs".into(),
            site: "github.com".into(),
            account: account.into(),
            last_seen,
        };
        let writer = Store::open(&db.path()).unwrap().into_writer();
        writer.save_persona_site(row("octocat", 1));
        writer.save_persona_site(row("hubot", 2));
        drop(writer);
        let rows = Store::open(&db.path()).unwrap().persona_sites().unwrap();
        assert_eq!(rows, [row("hubot", 2)]);
    }

    #[test]
    fn a_sites_bounce_record_is_kept_and_replaced() {
        let db = TempDb::new("bounce");
        let row = |touched, bounced| Bounce {
            persona: "tabs".into(),
            site: "tracker.example".into(),
            touched,
            bounced,
            origin: "https://t.tracker.example".into(),
        };
        let writer = Store::open(&db.path()).unwrap().into_writer();
        writer.save_bounce(row(0, 5));
        writer.save_bounce(row(7, 5));
        drop(writer);
        assert_eq!(
            Store::open(&db.path()).unwrap().bounces().unwrap(),
            [row(7, 5)]
        );
    }

    #[test]
    fn a_personas_truth_mode_is_kept_changed_and_switched_off() {
        let db = TempDb::new("persona-truth");
        let row = |site: &str, scope: &str| PersonaTruth {
            persona: "tabs".into(),
            site: site.into(),
            scope: scope.into(),
        };
        let writer = Store::open(&db.path()).unwrap().into_writer();
        writer.save_truth("tabs", "speedtest.net", Some("hardware"));
        writer.save_truth("tabs", "speedtest.net", Some("everything"));
        writer.save_truth("tabs", "maps.example", Some("location"));
        writer.save_truth("tabs", "gone.example", Some("hardware"));
        writer.save_truth("tabs", "gone.example", None);
        writer.save_truth("tabs", "bad.example", Some("nothing"));
        drop(writer);
        let rows = Store::open(&db.path()).unwrap().persona_truths().unwrap();
        assert_eq!(
            rows,
            [
                row("maps.example", "location"),
                row("speedtest.net", "everything")
            ],
            "a scope the table does not know is refused"
        );
    }

    #[test]
    fn personas_are_saved_changed_and_kept_in_order() {
        let db = TempDb::new("personas");
        let persona = |id: &str, label: &str| StoredPersona {
            id: id.into(),
            label: label.into(),
            colour: "#4c9aff".into(),
            glyph: "W".into(),
            character_json: "{}".into(),
            seed: vec![7; 32],
            symbol: String::new(),
        };
        let writer = Store::open(&db.path()).unwrap().into_writer();
        writer.save_persona(persona("tabs", "Work"));
        writer.save_persona(persona("0a1b2c3d", "Freelance"));
        // An edited identity and a symbol (D158) replace what was kept.
        let edited = StoredPersona {
            character_json: r#"{"name":"Ada"}"#.into(),
            symbol: "🦊".into(),
            ..persona("tabs", "Day job")
        };
        writer.save_persona(edited.clone());
        drop(writer);
        let stored = Store::open(&db.path()).unwrap().personas().unwrap();
        assert_eq!(stored, [edited, persona("0a1b2c3d", "Freelance")]);
        assert!(!format!("{stored:?}").contains("7, 7"), "no seed in Debug");
    }

    /// Reads until `read` gives something, for at most ten seconds: the writer is another
    /// thread, and a slow machine may take a while to get there.
    fn eventually<T>(mut read: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(value) = read() {
                return value;
            }
            assert!(Instant::now() < deadline, "not written within ten seconds");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_writer_debounces_and_writes_everything_before_it_stops() {
        let db = TempDb::new("writer");
        let writer = Store::open(&db.path()).unwrap().into_writer();
        let reader = Store::open(&db.path()).unwrap();
        let first_change = Instant::now();
        writer.save_session(vec![session(&["a"], 0)]);
        writer.save_session(vec![session(&["a", "b"], 1)]);
        writer.set(NAME, &"saved".to_string());
        // The writer takes jobs in order, so once the setting is on disk both sessions have been
        // seen. The setting does not wait; the session waits SESSION_DELAY from its first change.
        let setting = eventually(|| reader.get(NAME).unwrap());
        assert_eq!(setting, "saved");
        if !reader.session().unwrap().is_empty() {
            assert!(
                first_change.elapsed() >= SESSION_DELAY,
                "the session was not delayed"
            );
        }
        // Then it is written by itself, the later session in place of the earlier.
        let saved = eventually(|| reader.session().unwrap().pop());
        assert!(first_change.elapsed() >= SESSION_DELAY);
        assert_eq!(saved.tabs.len(), 2);
        // Dropping the writer writes what is pending, with no waiting: `drop` closes the channel,
        // and the thread takes every job sent before that, writes, and ends before `drop` returns.
        writer.save_session(vec![session(&["z"], 0)]);
        writer.set(FLAG, &true);
        drop(writer);
        assert_eq!(reader.session().unwrap()[0].tabs[0].url, "z");
        assert_eq!(reader.get(FLAG).unwrap(), Some(true));
    }

    #[test]
    fn closed_windows_are_kept_newest_first_up_to_the_cap() {
        let mut store = Store::open_in_memory().unwrap();
        let closed = |n: i64| ClosedWindow {
            closed_at: 1000 + n,
            session: Session {
                window: Some(WindowBounds {
                    x: n as i32,
                    y: 0,
                    width: 800,
                    height: 600,
                    maximized: false,
                    screen: Some([0, 0, 1920, 1080]),
                    strip: Some(true),
                    sidebar_width: None,
                }),
                tabs: (0..2)
                    .map(|i| SavedTab {
                        url: format!("https://{n}-{i}.example/"),
                        parent: (i == 1).then_some(0),
                        ..SavedTab::default()
                    })
                    .collect(),
                active: 1,
                space: Some(n),
                parked: false,
            },
        };
        // A window with no tab is not kept.
        store.add_closed_window(&ClosedWindow::default()).unwrap();
        assert!(store.closed_windows().unwrap().is_empty());
        for n in 0..12 {
            store.add_closed_window(&closed(n)).unwrap();
        }
        let kept = store.closed_windows().unwrap();
        let at: Vec<i64> = kept.iter().map(|c| c.closed_at).collect();
        assert_eq!(at, (2..12).rev().map(|n| 1000 + n).collect::<Vec<_>>());
        assert_eq!(kept[0], closed(11));
        // One opened again goes; the rest keep their order.
        store.remove_closed_window(1005).unwrap();
        store.remove_closed_window(42).unwrap();
        let at: Vec<i64> = (store.closed_windows().unwrap().iter())
            .map(|c| c.closed_at)
            .collect();
        assert_eq!(at, [1011, 1010, 1009, 1008, 1007, 1006, 1004, 1003, 1002]);
        store.add_closed_window(&closed(20)).unwrap();
        let kept = store.closed_windows().unwrap();
        assert_eq!((kept[0].closed_at, kept.len()), (1020, 10));
        assert_eq!(kept[3], closed(9));
        // The open session is not touched.
        assert!(store.session().unwrap().is_empty());
    }

    #[test]
    fn the_shelf_keeps_closed_tabs_until_restored_or_expired() {
        let store = Store::open_in_memory().unwrap();
        let item = |id, at| ShelfItem {
            id,
            url: format!("https://{id}.example/"),
            title: "A page".into(),
            persona: "tabs".into(),
            trail: (id == 2).then(|| "diskvibe".into()),
            shelved_at: at,
            scroll: (0, id as i32 * 1000),
        };
        for (id, at) in [(1, 100), (2, 300), (3, 200)] {
            store.save_shelf(&ShelfWrite::Add(item(id, at))).unwrap();
        }
        assert_eq!(
            store.shelf().unwrap(),
            [item(1, 100), item(3, 200), item(2, 300)]
        );
        store.save_shelf(&ShelfWrite::Remove(3)).unwrap();
        store.save_shelf(&ShelfWrite::Expire(200)).unwrap();
        assert_eq!(store.shelf().unwrap(), [item(2, 300)]);
    }

    #[test]
    fn downloads_are_kept_changed_pruned_and_cleared() {
        let mut store = Store::open_in_memory().unwrap();
        let row = |id, started_at, state| DownloadRow {
            id,
            url: format!("https://files.example/{id}.zip"),
            name: format!("{id}.zip"),
            path: format!("C:\\Downloads\\{id}.zip"),
            size: 10 * id,
            mime: "application/zip".into(),
            site: "example.org".into(),
            persona: "work".into(),
            started_at,
            ended_at: (state != DownloadStatus::InProgress).then_some(started_at + 5),
            state,
        };
        for d in [
            row(1, 100, DownloadStatus::Done),
            row(2, 300, DownloadStatus::InProgress),
            row(3, 200, DownloadStatus::Cancelled),
            row(4, 400, DownloadStatus::Done),
        ] {
            store.save_download(&DownloadWrite::Save(d)).unwrap();
        }
        // A change: the same id again, its state and end; its start and persona stay.
        let removed = DownloadRow {
            persona: "other".into(),
            ..row(4, 400, DownloadStatus::Removed)
        };
        store.save_download(&DownloadWrite::Save(removed)).unwrap();
        // Pruned before 150; the one left running by the last run is failed. Newest first.
        let kept = store.downloads(150).unwrap();
        let failed = DownloadRow {
            ended_at: None,
            ..row(2, 300, DownloadStatus::Failed)
        };
        assert_eq!(
            kept,
            [
                row(4, 400, DownloadStatus::Removed),
                failed,
                row(3, 200, DownloadStatus::Cancelled)
            ]
        );
        // Clear: older than 350 goes, then all; a running one stays.
        store
            .save_download(&DownloadWrite::Save(row(5, 50, DownloadStatus::InProgress)))
            .unwrap();
        store.save_download(&DownloadWrite::Clear(350)).unwrap();
        let ids = |store: &mut Store| -> Vec<i64> {
            let rows = store
                .connection
                .prepare("SELECT id FROM download ORDER BY id");
            let mut rows = rows.unwrap();
            rows.query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert_eq!(ids(&mut store), [4, 5]);
        store
            .save_download(&DownloadWrite::Clear(i64::MAX))
            .unwrap();
        assert_eq!(ids(&mut store), [5]);
    }

    #[test]
    fn bookmarks_are_kept_replaced_and_deleted() {
        let db = TempDb::new("bookmarks");
        let mut store = Store::open(&db.path()).unwrap();
        let mark = |id, title: &str| Bookmark {
            id,
            url: format!("https://{id}.example/"),
            title: title.into(),
            folder: "Work / Tools".into(),
            added: 100 + id,
        };
        store
            .save_bookmarks(&[mark(1, "One"), mark(2, "Two")])
            .unwrap();
        store.save_bookmarks(&[mark(1, "Renamed")]).unwrap();
        assert_eq!(
            store.bookmarks().unwrap(),
            [mark(1, "Renamed"), mark(2, "Two")]
        );
        let writer = store.into_writer();
        writer.delete_bookmark(1);
        writer.flush();
        let store = Store::open(&db.path()).unwrap();
        assert_eq!(store.bookmarks().unwrap(), [mark(2, "Two")]);
    }

    #[test]
    fn named_sessions_keep_their_tabs_in_order() {
        let db = TempDb::new("named");
        let mut store = Store::open(&db.path()).unwrap();
        let tab = |url: &str, parent| SavedTab {
            url: url.into(),
            title: "T".into(),
            persona: "work".into(),
            parent,
            ..SavedTab::default()
        };
        let session = NamedSession {
            id: 3,
            name: "diskvibe".into(),
            created: 100,
            tabs: vec![
                SavedTab {
                    trail: Some("disks".into()),
                    group: Some(TabGroup {
                        id: 1,
                        name: "Tools".into(),
                        colour: "coral".into(),
                        folded: false,
                    }),
                    ..tab("https://a.example/", None)
                },
                SavedTab {
                    scroll: (0, 2400),
                    ..tab("https://b.example/", Some(0))
                },
            ],
            summary: String::new(),
        };
        store.save_named_session(&session).unwrap();
        assert_eq!(
            store.named_sessions().unwrap(),
            std::slice::from_ref(&session)
        );
        let writer = store.into_writer();
        writer.summarise_session(3, "Comparing two disk tools");
        writer.flush();
        let store = Store::open(&db.path()).unwrap();
        let summary = &store.named_sessions().unwrap()[0].summary;
        assert_eq!(summary, "Comparing two disk tools");
        let writer = store.into_writer();
        writer.delete_named_session(3);
        writer.flush();
        let store = Store::open(&db.path()).unwrap();
        assert!(store.named_sessions().unwrap().is_empty());
        let count: i64 = (store.connection)
            .query_row("SELECT COUNT(*) FROM named_session_tab", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "a session's tabs go with it");
    }
}
