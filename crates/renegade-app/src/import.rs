//! Import from another browser on this computer (docs/specs/experience.md, "Bring your stuff";
//! D156): every profile of Chromium's family and of Firefox. Here: the profiles, bookmarks
//! (`Bookmarks` JSON, `places.sqlite`), history (`History`, `places.sqlite`) and the last
//! session's open tabs (`Sessions/Session_*`, `sessionstore.jsonlz4`); sign-ins and passwords are
//! [`secrets`]'. Databases are read from a copy, since the browser may have them open.

pub mod secrets;

use renegade_store::Bookmark;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most history entries one import brings, the latest: it runs while Settings waits.
/// ponytail: on the request's thread, about a second at this size; a worker thread if it grows.
pub const MOST: u32 = 10_000;

/// Chromium's browsers: id, name, and their `User Data` folder under `%LOCALAPPDATA%`.
const CHROMIUM: [(&str, &str, &str); 5] = [
    ("chrome", "Google Chrome", "Google/Chrome/User Data"),
    ("edge", "Microsoft Edge", "Microsoft/Edge/User Data"),
    ("brave", "Brave", "BraveSoftware/Brave-Browser/User Data"),
    ("vivaldi", "Vivaldi", "Vivaldi/User Data"),
    ("chromium", "Chromium", "Chromium/User Data"),
];

/// A browser's profile to import from.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// The browser's id and the profile's folder: `chrome:Profile 1`.
    pub id: String,
    /// The browser's name, and the profile's when the browser has more than one.
    pub name: String,
    /// The browser's name alone: what the log may say (a profile's name may be a person's).
    pub browser: String,
    pub firefox: bool,
    /// Its profile's folder.
    pub dir: PathBuf,
}

/// A tab open in a browser's last session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
}

/// A bookmark or a page of the history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub url: String,
    pub title: String,
    /// The folders a bookmark is in, joined with " / ".
    pub folder: String,
    /// When it was added or last visited, in milliseconds since 1970.
    pub at: i64,
}

/// Every profile found, from `%LOCALAPPDATA%` (`local`) and `%APPDATA%` (`roaming`): each
/// Chromium browser's in `Local State`'s list (else `Default`), then Firefox's, the one used
/// last first.
pub fn sources(local: &Path, roaming: &Path) -> Vec<Source> {
    let mut found = Vec::new();
    for (id, browser, data) in CHROMIUM {
        let data = local.join(data);
        let state = std::fs::read_to_string(data.join("Local State")).unwrap_or_default();
        let state: Value = serde_json::from_str(&state).unwrap_or_default();
        let mut profiles: Vec<(String, String)> = (state["profile"]["info_cache"].as_object())
            .map(|cache| {
                let name = |v: &Value| v["name"].as_str().unwrap_or_default().to_owned();
                cache
                    .iter()
                    .map(|(dir, v)| (dir.clone(), name(v)))
                    .collect()
            })
            .unwrap_or_default();
        if profiles.is_empty() {
            profiles.push(("Default".into(), String::new()));
        }
        profiles.retain(|(dir, _)| {
            let dir = data.join(dir);
            dir.join("Bookmarks").exists() || dir.join("History").exists()
        });
        let many = profiles.len() > 1;
        for (dir, name) in profiles {
            let shown = if name.is_empty() { &dir } else { &name };
            found.push(Source {
                id: format!("{id}:{dir}"),
                name: match many {
                    true => format!("{browser} ({shown})"),
                    false => browser.into(),
                },
                browser: browser.into(),
                firefox: false,
                dir: data.join(dir),
            });
        }
    }
    let profiles = std::fs::read_dir(roaming.join("Mozilla/Firefox/Profiles"));
    let mut firefox: Vec<_> = (profiles.into_iter().flatten().flatten())
        .filter_map(|entry| {
            let places = entry.path().join("places.sqlite");
            let modified = places.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    firefox.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let many = firefox.len() > 1;
    for (_, dir) in firefox {
        let folder = dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        // `abcd1234.default-release`: the part after the random one.
        let name = folder.split_once('.').map_or(folder.as_str(), |(_, n)| n);
        found.push(Source {
            id: format!("firefox:{folder}"),
            name: match many {
                true => format!("Firefox ({name})"),
                false => "Firefox".into(),
            },
            browser: "Firefox".into(),
            firefox: true,
            dir,
        });
    }
    found
}

/// Microseconds since 1601 (Chromium's clock) in milliseconds since 1970.
fn from_webkit(us: i64) -> i64 {
    us / 1000 - 11_644_473_600_000
}

fn web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// `source`'s bookmarks, in its order.
pub fn bookmarks(source: &Source) -> Result<Vec<Entry>, String> {
    if source.firefox {
        return firefox_bookmarks(&source.dir.join("places.sqlite"));
    }
    let text = std::fs::read_to_string(source.dir.join("Bookmarks"))
        .map_err(|e| format!("could not read its bookmarks: {e}"))?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("its bookmarks: {e}"))?;
    let mut found = Vec::new();
    if let Some(roots) = json["roots"].as_object() {
        for root in roots.values().filter(|r| r.is_object()) {
            chromium_folder(root, "", &mut found);
        }
    }
    Ok(found)
}

fn chromium_folder(node: &Value, path: &str, found: &mut Vec<Entry>) {
    let name = node["name"].as_str().unwrap_or_default();
    let path = match path {
        "" => name.to_owned(),
        _ => format!("{path} / {name}"),
    };
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        match child["type"].as_str() {
            Some("folder") => chromium_folder(child, &path, found),
            Some("url") => {
                let url = child["url"].as_str().unwrap_or_default();
                let added = child["date_added"].as_str().and_then(|d| d.parse().ok());
                if web(url) {
                    found.push(Entry {
                        url: url.into(),
                        title: child["name"].as_str().unwrap_or_default().into(),
                        folder: path.clone(),
                        at: added.map_or(0, from_webkit),
                    });
                }
            }
            _ => {}
        }
    }
}

/// A copy of database `path` (and its write-ahead log) opened read-only; removed when dropped.
struct Copy {
    connection: Option<Connection>,
    files: Vec<PathBuf>,
}

impl Copy {
    fn open(path: &Path) -> Result<Self, String> {
        // One name per copy: two imports may copy files of the same name at once.
        static COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("db");
        let copied = format!("renegade-import-{}-{n}-{name}", std::process::id());
        let to = std::env::temp_dir().join(&copied);
        let mut copy = Self {
            connection: None,
            files: Vec::new(),
        };
        std::fs::copy(path, &to).map_err(|e| {
            format!("could not read {name} ({e}); close that browser and try again")
        })?;
        copy.files.push(to.clone());
        let wal = path.with_file_name(format!("{name}-wal"));
        let wal_to = to.with_file_name(format!("{copied}-wal"));
        if std::fs::copy(&wal, &wal_to).is_ok() {
            copy.files.push(wal_to);
        }
        let connection = Connection::open_with_flags(&to, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("could not open {name}: {e}"))?;
        copy.connection = Some(connection);
        Ok(copy)
    }

    fn connection(&self) -> Result<&Connection, String> {
        self.connection.as_ref().ok_or_else(|| "not open".into())
    }

    fn query(
        &self,
        sql: &str,
        since: i64,
        row: impl Fn(&rusqlite::Row) -> rusqlite::Result<Entry>,
    ) -> Result<Vec<Entry>, String> {
        let connection = self.connection()?;
        let read = || -> rusqlite::Result<Vec<Entry>> {
            let mut statement = connection.prepare(sql)?;
            let rows = statement.query_map([since], row)?;
            rows.collect()
        };
        read().map_err(|e| format!("could not read it: {e}"))
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        self.connection = None;
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
    }
}

fn firefox_bookmarks(places: &Path) -> Result<Vec<Entry>, String> {
    let copy = Copy::open(places)?;
    // Every row, folders too: (id, parent, folder?, title, url, added in µs since 1970).
    let sql = "SELECT b.id, b.parent, b.type, COALESCE(b.title, ''), COALESCE(p.url, ''),
                      COALESCE(b.dateAdded, 0)
               FROM moz_bookmarks b LEFT JOIN moz_places p ON p.id = b.fk
               WHERE ?1 = ?1 ORDER BY b.parent, b.position";
    let rows = copy.query(sql, 0, |row| {
        // Packed into an entry: folder = "id parent type", for the walk below.
        Ok(Entry {
            folder: format!(
                "{} {} {}",
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?
            ),
            title: row.get(3)?,
            url: row.get(4)?,
            at: row.get::<_, i64>(5)? / 1000,
        })
    })?;
    let ids = |e: &Entry| -> (i64, i64, i64) {
        let mut parts = e.folder.split(' ').map(|p| p.parse().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0);
        (next(), next(), next())
    };
    // Folders by id: (title, parent). Firefox's own roots by their names in its window.
    let folders: std::collections::HashMap<i64, (String, i64)> = (rows.iter())
        .filter(|e| ids(e).2 == 2)
        .map(|e| {
            let title = match e.title.as_str() {
                "toolbar" => "Bookmarks Toolbar",
                "menu" => "Bookmarks Menu",
                "unfiled" => "Other Bookmarks",
                "mobile" => "Mobile Bookmarks",
                t => t,
            };
            (ids(e).0, (title.to_owned(), ids(e).1))
        })
        .collect();
    let path = |mut parent: i64| {
        let mut names = Vec::new();
        while let Some((title, up)) = folders.get(&parent).filter(|_| names.len() < 64) {
            if !title.is_empty() {
                names.push(title.clone());
            }
            parent = *up;
        }
        names.reverse();
        names.join(" / ")
    };
    let marks = rows.iter().filter(|e| ids(e).2 == 1 && web(&e.url));
    Ok(marks
        .map(|e| Entry {
            url: e.url.clone(),
            title: e.title.clone(),
            folder: path(ids(e).1),
            at: e.at,
        })
        .collect())
}

/// `source`'s history since `since` (milliseconds since 1970), oldest first: each page once, at
/// its last visit, the latest [`MOST`] at most.
pub fn history(source: &Source, since: i64) -> Result<Vec<Entry>, String> {
    let row = |row: &rusqlite::Row| {
        Ok(Entry {
            url: row.get(0)?,
            title: row.get(1)?,
            at: row.get(2)?,
            ..Entry::default()
        })
    };
    let mut found = if source.firefox {
        let copy = Copy::open(&source.dir.join("places.sqlite"))?;
        let sql = format!(
            "SELECT url, COALESCE(title, ''), last_visit_date / 1000 FROM moz_places
             WHERE last_visit_date / 1000 >= ?1 AND hidden = 0
             ORDER BY last_visit_date DESC LIMIT {MOST}"
        );
        copy.query(&sql, since, row)?
    } else {
        let copy = Copy::open(&source.dir.join("History"))?;
        let sql = format!(
            "SELECT url, title, last_visit_time / 1000 - 11644473600000 FROM urls
             WHERE last_visit_time / 1000 - 11644473600000 >= ?1 AND hidden = 0
             ORDER BY last_visit_time DESC LIMIT {MOST}"
        );
        copy.query(&sql, since, row)?
    };
    found.retain(|e| web(&e.url));
    found.reverse();
    Ok(found)
}

/// The icons `source` keeps for `hosts` (D159): (host, PNG), each host's largest up to 32
/// pixels. Chromium's `Favicons` only; ponytail: Firefox's `favicons.sqlite` keeps them by page
/// too, add it if its users ask. A source without icons gives none.
pub fn favicons(source: &Source, hosts: &HashSet<String>) -> Vec<(String, Vec<u8>)> {
    let file = source.dir.join("Favicons");
    if source.firefox || hosts.is_empty() || !file.exists() {
        return Vec::new();
    }
    let read = || -> Result<HashMap<String, Vec<u8>>, String> {
        let copy = Copy::open(&file)?;
        let mut statement = (copy.connection()?)
            .prepare(
                "SELECT m.page_url, b.image_data FROM icon_mapping m
                 JOIN favicon_bitmaps b ON b.icon_id = m.icon_id
                 WHERE b.width <= 32 AND length(b.image_data) > 0 ORDER BY b.width",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|e| e.to_string())?;
        let mut found = HashMap::new();
        // Smallest first: a host's larger icon replaces its smaller one.
        for (page, png) in rows.flatten() {
            if let Some(host) = renegade_shield::host(&page).filter(|h| hosts.contains(h)) {
                found.insert(host, png);
            }
        }
        Ok(found)
    };
    match read() {
        Ok(found) => found.into_iter().collect(),
        Err(e) => {
            log::warn!("no icons from {}: {e}", source.browser);
            Vec::new()
        }
    }
}

/// How to export `browser`'s passwords to a CSV file, for those Renegade cannot read.
pub fn export_steps(browser: &str) -> &'static str {
    match browser {
        "Firefox" => "export them in Firefox (about:logins, the ⋯ menu, Export passwords)",
        "Microsoft Edge" => "export them in Edge (edge://settings/passwords, ⋯, Export passwords)",
        "Brave" => "export them in Brave (brave://password-manager/settings, Export passwords)",
        _ => "export them in that browser (chrome://password-manager/settings, Export passwords)",
    }
}

/// `source`'s open tabs in its last session (the one it has open, while it runs), per window, in
/// order; web pages only, and a window left with none left out.
pub fn tabs(source: &Source) -> Result<Vec<Vec<Tab>>, String> {
    let read = |file: &Path| {
        std::fs::read(file).map_err(|e| {
            format!("could not read its open tabs ({e}); close that browser and try again")
        })
    };
    let unreadable = "its open tabs are in a file Renegade cannot read";
    let windows = if source.firefox {
        let files = [
            "sessionstore-backups/recovery.jsonlz4",
            "sessionstore.jsonlz4",
        ];
        let file = files
            .iter()
            .map(|f| source.dir.join(f))
            .find(|f| f.exists());
        let data = read(&file.ok_or("it has no open tabs saved")?)?;
        let json = mozlz4(&data).ok_or(unreadable)?;
        let json: Value = serde_json::from_slice(&json).map_err(|_| unreadable)?;
        firefox_tabs(&json)
    } else {
        let files = std::fs::read_dir(source.dir.join("Sessions"));
        let newest = (files.into_iter().flatten().flatten())
            .filter(|e| e.file_name().to_string_lossy().starts_with("Session_"))
            .max_by_key(|e| e.file_name());
        let data = read(&newest.ok_or("it has no open tabs saved")?.path())?;
        snss(&data).ok_or(unreadable)?
    };
    let windows = windows.into_iter().map(|w| {
        let tabs = w.into_iter().filter(|t| web(&t.url));
        tabs.collect::<Vec<_>>()
    });
    Ok(windows.filter(|w| !w.is_empty()).collect())
}

/// The windows of a Chromium session file (SNSS, version 1 or 3): its commands replayed. Each
/// command is a 16-bit size, then an id and its payload; ids from Chromium's
/// `session_service_commands.cc`. ponytail: a navigation list pruned (ids 5, 11, 24) keeps its
/// old entries; the selected entry, written again as it changes, is the one that counts.
fn snss(data: &[u8]) -> Option<Vec<Vec<Tab>>> {
    #[derive(Default)]
    struct Open {
        window: i32,
        index: i32,
        selected: Option<i32>,
        pinned: bool,
        navigations: BTreeMap<i32, (String, String)>,
    }
    if data.get(..4)? != b"SNSS" {
        return None;
    }
    let int = |b: &[u8], at: usize| Some(i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let mut tabs: HashMap<i32, Open> = HashMap::new();
    let mut closed_windows = HashSet::new();
    let mut at = 8;
    while let Some(size) = data.get(at..at + 2) {
        let size = usize::from(u16::from_le_bytes([size[0], size[1]]));
        let Some(command) = data.get(at + 2..at + 2 + size).filter(|c| !c.is_empty()) else {
            break;
        };
        at += 2 + size;
        let (id, body) = (command[0], &command[1..]);
        match (id, int(body, 0), int(body, 4)) {
            (0, Some(window), Some(tab)) => tabs.entry(tab).or_default().window = window,
            (2, Some(tab), Some(index)) => tabs.entry(tab).or_default().index = index,
            (6, ..) => {
                if let Some((tab, index, url, title)) = navigation(body) {
                    let navigations = &mut tabs.entry(tab).or_default().navigations;
                    navigations.insert(index, (url, title));
                }
            }
            (7, Some(tab), Some(index)) => tabs.entry(tab).or_default().selected = Some(index),
            (12, Some(tab), _) => tabs.entry(tab).or_default().pinned = body.get(4) == Some(&1),
            (16, Some(tab), _) => drop(tabs.remove(&tab)),
            (17, Some(window), _) => drop(closed_windows.insert(window)),
            _ => {}
        }
    }
    let mut open: Vec<Open> = (tabs.into_values())
        .filter(|t| !closed_windows.contains(&t.window))
        .collect();
    open.sort_by_key(|t| (t.window, t.index));
    let mut windows: Vec<(i32, Vec<Tab>)> = Vec::new();
    for t in open {
        let shown = (t.selected.and_then(|i| t.navigations.get(&i)))
            .or_else(|| t.navigations.values().next_back());
        let Some((url, title)) = shown.cloned() else {
            continue;
        };
        let tab = Tab {
            url,
            title,
            pinned: t.pinned,
        };
        match windows.last_mut() {
            Some((window, tabs)) if *window == t.window => tabs.push(tab),
            _ => windows.push((t.window, vec![tab])),
        }
    }
    Some(windows.into_iter().map(|(_, tabs)| tabs).collect())
}

/// A pickled navigation (command 6): its tab, index, address and title. A pickle is a 32-bit
/// payload size, then fields each padded to 4 bytes: a string is its length and bytes, a UTF-16
/// string its length in units and those.
fn navigation(body: &[u8]) -> Option<(i32, i32, String, String)> {
    let int = |at: usize| Some(i32::from_le_bytes(body.get(at..at + 4)?.try_into().ok()?));
    let (tab, index) = (int(4)?, int(8)?);
    let length = usize::try_from(int(12)?).ok()?;
    let url = String::from_utf8_lossy(body.get(16..16 + length)?).into_owned();
    let at = 16 + length.div_ceil(4) * 4;
    let units = usize::try_from(int(at)?).ok()?;
    let title = body.get(at + 4..at + 4 + units * 2)?;
    let title: Vec<u16> = (title.as_chunks::<2>().0.iter())
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    Some((tab, index, url, String::from_utf16_lossy(&title)))
}

/// Firefox's windows: each tab's current entry (`index` counts from 1); hidden tabs left out.
fn firefox_tabs(json: &Value) -> Vec<Vec<Tab>> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let tab = |t: &Value| {
        let entries = list(&t["entries"]);
        let index = t["index"].as_u64().map_or(entries.len(), |i| i as usize);
        let entry = entries.get(index.checked_sub(1)?)?;
        Some(Tab {
            url: entry["url"].as_str()?.to_owned(),
            title: entry["title"].as_str().unwrap_or_default().to_owned(),
            pinned: t["pinned"] == true,
        })
    };
    let window = |w: &Value| {
        let tabs = list(&w["tabs"]);
        tabs.iter()
            .filter(|t| t["hidden"] != true)
            .filter_map(tab)
            .collect()
    };
    list(&json["windows"]).iter().map(window).collect()
}

/// The most a session file may say it unpacks to.
const MOZLZ4_MOST: usize = 256 << 20;

/// A Firefox `.jsonlz4` file unpacked: `mozLz40\0`, the unpacked size (32 bits), an LZ4 block.
fn mozlz4(data: &[u8]) -> Option<Vec<u8>> {
    if data.get(..8)? != b"mozLz40\0" {
        return None;
    }
    let size = u32::from_le_bytes(data.get(8..12)?.try_into().ok()?) as usize;
    (size <= MOZLZ4_MOST).then(|| lz4_block(&data[12..], size))?
}

/// An LZ4 block: sequences of a token (the literals' and the match's lengths), literals and a
/// match (a 16-bit offset back into what is unpacked); the last sequence has literals only.
fn lz4_block(src: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    let mut at = 0;
    let length = |at: &mut usize, mut n: usize| {
        if n == 15 {
            loop {
                let more = *src.get(*at)?;
                *at += 1;
                n += usize::from(more);
                if more != 255 {
                    break;
                }
            }
        }
        Some(n)
    };
    loop {
        let token = *src.get(at)?;
        at += 1;
        let literals = length(&mut at, usize::from(token >> 4))?;
        out.extend_from_slice(src.get(at..at + literals)?);
        at += literals;
        if at == src.len() {
            break;
        }
        let offset = usize::from(u16::from_le_bytes([*src.get(at)?, *src.get(at + 1)?]));
        at += 2;
        let matched = length(&mut at, usize::from(token & 15))? + 4;
        if offset == 0 || offset > out.len() || out.len() + matched > size {
            return None;
        }
        let from = out.len() - offset;
        for i in 0..matched {
            out.push(out[from + i]);
        }
    }
    (out.len() == size).then_some(out)
}

/// The bookmarks to add for `entries`: those whose address is not bookmarked yet, once each, with
/// ids from `next`. One without a date is added `now`.
pub fn new_bookmarks(have: &[Bookmark], entries: Vec<Entry>, next: i64, now: i64) -> Vec<Bookmark> {
    let mut added: Vec<Bookmark> = Vec::new();
    for entry in entries {
        let known = |url: &str| url == entry.url;
        if have.iter().any(|b| known(&b.url)) || added.iter().any(|b| known(&b.url)) {
            continue;
        }
        added.push(Bookmark {
            id: next + added.len() as i64,
            url: entry.url,
            title: entry.title,
            folder: entry.folder,
            added: if entry.at > 0 { entry.at } else { now },
        });
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own in the temp directory, removed when dropped.
    pub struct Temp(pub PathBuf);

    impl Temp {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "renegade-import-test-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const DAY: i64 = 86_400_000;
    const T: i64 = 1_800_000_000_000;

    fn webkit(ms: i64) -> i64 {
        (ms + 11_644_473_600_000) * 1000
    }

    #[test]
    fn chromes_bookmarks_and_history_from_a_profile() {
        let temp = Temp::new("chrome");
        let dir = temp.0.join("Google/Chrome/User Data/Default");
        std::fs::create_dir_all(&dir).unwrap();
        let bookmarks = serde_json::json!({ "roots": {
            "bookmark_bar": { "type": "folder", "name": "Bookmarks bar", "children": [
                { "type": "url", "name": "Docs", "url": "https://docs.example/", "date_added": webkit(T).to_string() },
                { "type": "folder", "name": "Work", "children": [
                    { "type": "url", "name": "Repo", "url": "https://git.example/me" },
                    { "type": "url", "name": "Script", "url": "javascript:void(0)" }
                ]}
            ]},
            "other": { "type": "folder", "name": "Other bookmarks", "children": [] },
            "sync_transaction_version": "1"
        }});
        std::fs::write(dir.join("Bookmarks"), bookmarks.to_string()).unwrap();
        let db = Connection::open(dir.join("History")).unwrap();
        db.execute_batch(
            "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT,
             visit_count INTEGER, last_visit_time INTEGER, hidden INTEGER);",
        )
        .unwrap();
        for (url, at, hidden) in [
            ("https://new.example/", T, 0),
            ("https://old.example/", T - 100 * DAY, 0),
            ("https://hidden.example/", T, 1),
            ("chrome://settings/", T, 0),
            ("https://mid.example/", T - DAY, 0),
        ] {
            db.execute(
                "INSERT INTO urls (url, title, visit_count, last_visit_time, hidden)
                 VALUES (?1, 'T', 1, ?2, ?3)",
                rusqlite::params![url, webkit(at), hidden],
            )
            .unwrap();
        }
        drop(db);
        let found = sources(&temp.0, &temp.0.join("none"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Google Chrome");
        let marks = super::bookmarks(&found[0]).unwrap();
        let shown: Vec<(&str, &str)> = marks
            .iter()
            .map(|e| (e.url.as_str(), e.folder.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("https://docs.example/", "Bookmarks bar"),
                ("https://git.example/me", "Bookmarks bar / Work"),
            ]
        );
        assert_eq!(marks[0].at, T);
        // The last 90 days, oldest first, web pages only, the copy gone afterwards.
        let pages = history(&found[0], T - 90 * DAY).unwrap();
        let urls: Vec<&str> = pages.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, ["https://mid.example/", "https://new.example/"]);
        assert_eq!(pages[1].at, T);
        // Icons for the hosts asked for, the largest up to 32 pixels.
        let db = Connection::open(dir.join("Favicons")).unwrap();
        db.execute_batch(
            "CREATE TABLE icon_mapping (page_url TEXT, icon_id INTEGER);
             CREATE TABLE favicon_bitmaps (icon_id INTEGER, width INTEGER, image_data BLOB);
             INSERT INTO icon_mapping VALUES ('https://new.example/a', 1), ('https://mid.example/', 2);
             INSERT INTO favicon_bitmaps VALUES (1, 16, x'01'), (1, 32, x'02'), (1, 64, x'03'), (2, 16, x'04');",
        )
        .unwrap();
        drop(db);
        let hosts = HashSet::from(["new.example".to_owned()]);
        assert_eq!(
            favicons(&found[0], &hosts),
            [("new.example".to_owned(), vec![2])]
        );
        let left = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
        let prefix = format!("renegade-import-{}-", std::process::id());
        assert!(!left.into_iter().any(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with(&prefix) && name.ends_with("-History")
        }));
    }

    #[test]
    fn firefoxs_bookmarks_and_history_from_its_profile() {
        let temp = Temp::new("firefox");
        let dir = temp.0.join("Mozilla/Firefox/Profiles/abc.default-release");
        std::fs::create_dir_all(&dir).unwrap();
        let db = Connection::open(dir.join("places.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT,
                                      last_visit_date INTEGER, hidden INTEGER);
             CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER,
                                         parent INTEGER, position INTEGER, title TEXT,
                                         dateAdded INTEGER);
             INSERT INTO moz_bookmarks VALUES (1, 2, NULL, 0, 0, '', 0);
             INSERT INTO moz_bookmarks VALUES (3, 2, NULL, 1, 0, 'toolbar', 0);
             INSERT INTO moz_bookmarks VALUES (10, 2, NULL, 3, 0, 'Reading', 0);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO moz_places VALUES (1, 'https://a.example/', 'A', ?1, 0)",
            [T * 1000],
        )
        .unwrap();
        db.execute(
            "INSERT INTO moz_places VALUES (2, 'place:sort=8', 'Recent', ?1, 0)",
            [T * 1000],
        )
        .unwrap();
        db.execute(
            "INSERT INTO moz_bookmarks VALUES (11, 1, 1, 10, 0, 'A page', ?1)",
            [T * 1000],
        )
        .unwrap();
        db.execute_batch("INSERT INTO moz_bookmarks VALUES (12, 1, 2, 3, 1, 'Recent', 0);")
            .unwrap();
        drop(db);
        let found = sources(&temp.0.join("none"), &temp.0);
        assert_eq!(found.len(), 1);
        assert!(found[0].firefox);
        let marks = super::bookmarks(&found[0]).unwrap();
        assert_eq!(
            marks,
            [Entry {
                url: "https://a.example/".into(),
                title: "A page".into(),
                folder: "Bookmarks Toolbar / Reading".into(),
                at: T,
            }]
        );
        let pages = history(&found[0], T - DAY).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(
            (pages[0].url.as_str(), pages[0].at),
            ("https://a.example/", T)
        );
    }

    #[test]
    fn every_profile_is_a_source() {
        let temp = Temp::new("profiles");
        let data = temp.0.join("Microsoft/Edge/User Data");
        for dir in ["Default", "Profile 2", "Profile 3"] {
            std::fs::create_dir_all(data.join(dir)).unwrap();
        }
        std::fs::write(data.join("Default/History"), "").unwrap();
        std::fs::write(data.join("Profile 2/Bookmarks"), "{}").unwrap();
        // Profile 3 has neither: never used.
        let state = serde_json::json!({ "profile": { "info_cache": {
            "Default": { "name": "Personal" },
            "Profile 2": { "name": "Work" },
            "Profile 3": { "name": "Empty" }
        }}});
        std::fs::write(data.join("Local State"), state.to_string()).unwrap();
        for dir in ["aa.default-release", "bb.dev"] {
            let profile = temp.0.join("Mozilla/Firefox/Profiles").join(dir);
            std::fs::create_dir_all(&profile).unwrap();
            std::fs::write(profile.join("places.sqlite"), "").unwrap();
        }
        let found = sources(&temp.0, &temp.0);
        let mut names: Vec<(&str, &str)> = (found.iter())
            .map(|s| (s.id.as_str(), s.name.as_str()))
            .collect();
        names[2..].sort();
        assert_eq!(
            names,
            [
                ("edge:Default", "Microsoft Edge (Personal)"),
                ("edge:Profile 2", "Microsoft Edge (Work)"),
                ("firefox:aa.default-release", "Firefox (default-release)"),
                ("firefox:bb.dev", "Firefox (dev)"),
            ]
        );
        assert!(found.iter().all(|s| s.browser != "Work"));
    }

    /// A Chromium session command: its size, id and payload.
    fn command(id: u8, payload: &[u8]) -> Vec<u8> {
        let size = u16::try_from(payload.len() + 1).unwrap();
        [&size.to_le_bytes()[..], &[id], payload].concat()
    }

    fn ints(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// Command 6: a pickled navigation.
    fn navigation(tab: i32, index: i32, url: &str, title: &str) -> Vec<u8> {
        let pad = |mut b: Vec<u8>| {
            b.resize(b.len().div_ceil(4) * 4, 0);
            b
        };
        let title: Vec<u8> = title.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let fields = [
            ints(&[tab, index, url.len() as i32]),
            pad(url.as_bytes().to_vec()),
            ints(&[(title.len() / 2) as i32]),
            pad(title),
            ints(&[0, 0]),
        ]
        .concat();
        let pickle = [ints(&[fields.len() as i32]), fields].concat();
        command(6, &pickle)
    }

    #[test]
    fn a_chromium_session_gives_its_windows_tabs() {
        let file = [
            b"SNSS".to_vec(),
            ints(&[3]),
            command(0, &ints(&[1, 10])), // tab 10 in window 1
            command(2, &ints(&[10, 1])), // at index 1
            command(0, &ints(&[1, 11])),
            command(2, &ints(&[11, 0])),
            command(12, &[11, 0, 0, 0, 1, 0, 0, 0]), // pinned
            command(0, &ints(&[2, 12])),             // window 2
            command(0, &ints(&[1, 13])),             // closed below
            command(0, &ints(&[3, 14])),             // its window closed below
            navigation(10, 0, "https://a.example/", "A"),
            navigation(10, 1, "https://a.example/next", "A, next"),
            command(7, &ints(&[10, 0])), // went back
            navigation(11, 0, "https://pinned.example/", "Pinned ü"),
            navigation(12, 0, "https://other.example/", "Other"),
            navigation(13, 0, "https://closed.example/", ""),
            navigation(14, 0, "https://gone.example/", ""),
            command(16, &[13, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]),
            command(17, &[3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]),
            command(255, &[1, 2, 3]),
        ]
        .concat();
        let windows = snss(&file).unwrap();
        let shown: Vec<Vec<(&str, &str, bool)>> = (windows.iter())
            .map(|w| {
                (w.iter())
                    .map(|t| (t.url.as_str(), t.title.as_str(), t.pinned))
                    .collect()
            })
            .collect();
        assert_eq!(
            shown,
            [
                vec![
                    ("https://pinned.example/", "Pinned ü", true),
                    ("https://a.example/", "A", false)
                ],
                vec![("https://other.example/", "Other", false)],
            ]
        );
        assert!(snss(b"NOPE\x01\x00\x00\x00").is_none());
    }

    #[test]
    fn firefoxs_session_unpacks_and_gives_its_tabs() {
        let json = serde_json::json!({ "windows": [{ "tabs": [
            { "entries": [{ "url": "https://a.example/", "title": "A" },
                          { "url": "https://a.example/2", "title": "A2" }], "index": 1 },
            { "entries": [{ "url": "https://b.example/", "title": "B" }], "index": 1, "pinned": true },
            { "entries": [{ "url": "https://hidden.example/" }], "index": 1, "hidden": true },
            { "entries": [{ "url": "about:newtab" }], "index": 1 }
        ]}, { "tabs": [{ "entries": [{ "url": "about:home" }], "index": 1 }] }]})
        .to_string();
        // A block of literals, then a match of 6 bytes 3 back, then the rest as literals.
        let (head, tail) = json.split_at(10);
        let mut block = vec![0xa2]; // 10 literals, a match of 2 + 4
        block.extend_from_slice(head.as_bytes());
        block.extend_from_slice(&3u16.to_le_bytes());
        let repeated: Vec<u8> = (0..6).map(|i| head.as_bytes()[7 + i % 3]).collect();
        // The last sequence: 15 or more literals, the rest of the length in bytes after it.
        let literals = |data: &[u8]| {
            let mut block = vec![0xf0];
            let mut n = data.len() - 15;
            while n >= 255 {
                block.push(255);
                n -= 255;
            }
            block.push(n as u8);
            [block, data.to_vec()].concat()
        };
        let rest = tail.as_bytes();
        block.extend(literals(rest));
        let unpacked = [head.as_bytes(), &repeated, rest].concat();
        let packed = |size: usize, block: &[u8]| {
            [&b"mozLz40\0"[..], &(size as u32).to_le_bytes(), block].concat()
        };
        assert_eq!(mozlz4(&packed(unpacked.len(), &block)).unwrap(), unpacked);
        // The JSON itself.
        let temp = Temp::new("session");
        std::fs::create_dir_all(temp.0.join("sessionstore-backups")).unwrap();
        let file = packed(json.len(), &literals(json.as_bytes()));
        let path = temp.0.join("sessionstore-backups/recovery.jsonlz4");
        std::fs::write(path, &file).unwrap();
        let source = Source {
            id: "firefox:x".into(),
            name: "Firefox".into(),
            browser: "Firefox".into(),
            firefox: true,
            dir: temp.0.clone(),
        };
        let windows = tabs(&source).unwrap();
        assert_eq!(windows.len(), 1);
        let urls: Vec<(&str, bool)> = (windows[0].iter())
            .map(|t| (t.url.as_str(), t.pinned))
            .collect();
        assert_eq!(
            urls,
            [("https://a.example/", false), ("https://b.example/", true)]
        );
        // Damaged: the size does not match.
        let mut bad = file;
        bad[8] ^= 1;
        assert!(mozlz4(&bad).is_none());
    }

    /// What this computer's browsers would give, in counts only (never a value, an address or a
    /// profile's name): `cargo test -p renegade-app real_browsers -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads this computer's browsers"]
    fn real_browsers() {
        let dir = |name| PathBuf::from(std::env::var_os(name).unwrap_or_default());
        for (i, source) in sources(&dir("LOCALAPPDATA"), &dir("APPDATA"))
            .iter()
            .enumerate()
        {
            let count =
                |r: Result<usize, String>| r.map_or_else(|_| "unread".into(), |n| n.to_string());
            let tabs = count(tabs(source).map(|w| w.iter().map(Vec::len).sum()));
            let marks = count(bookmarks(source).map(|b| b.len()));
            let pages = count(history(source, 0).map(|h| h.len()));
            let cookies = secrets::cookies(source, 0).map(|f| (f.items.len(), f.protected));
            let logins = secrets::logins(source).map(|f| (f.items.len(), f.protected));
            let pair = |r: Result<(usize, usize), String>| {
                r.map_or_else(|_| "unread".into(), |(n, p)| format!("{n} ({p} protected)"))
            };
            println!(
                "{} profile {i}: tabs {tabs}, bookmarks {marks}, history {pages}, cookies {}, passwords {}",
                source.browser,
                pair(cookies),
                pair(logins)
            );
        }
    }

    #[test]
    fn bookmarks_already_kept_are_not_added_twice() {
        let have = [Bookmark {
            id: 4,
            url: "https://a.example/".into(),
            ..Bookmark::default()
        }];
        let entry = |url: &str, at| Entry {
            url: url.into(),
            at,
            ..Entry::default()
        };
        let added = new_bookmarks(
            &have,
            vec![
                entry("https://a.example/", 1),
                entry("https://b.example/", 0),
                entry("https://b.example/", 2),
                entry("https://c.example/", 7),
            ],
            5,
            99,
        );
        let got: Vec<(i64, &str, i64)> = (added.iter())
            .map(|b| (b.id, b.url.as_str(), b.added))
            .collect();
        assert_eq!(
            got,
            [(5, "https://b.example/", 99), (6, "https://c.example/", 7)]
        );
    }
}
