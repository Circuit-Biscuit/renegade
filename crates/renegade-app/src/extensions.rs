//! Extensions (M9, docs/specs/extensions.md, D15, D85): packages checked before anything is
//! written, unpacked into `profile/extensions/<id>/<version>/`, the list kept as one setting, and
//! the folders the engine loads at its next start.
//!
//! A package is untrusted input: a `.crx` is read whole into memory, its CRX3 signatures checked,
//! its zip archive read with limits on size, count and names, and its manifest checked, all
//! before a single file reaches the disk.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use renegade_engine::{Engine, ViewId};
use renegade_store::{Setting, Writer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The installed extensions, as JSON (D85).
pub const EXTENSIONS: Setting<String> = Setting::new("extensions.installed");
/// Whether Settings › Extensions offers Load unpacked.
pub const DEVELOPER_MODE: Setting<bool> = Setting::new("extensions.developerMode");

/// Set when the user asked for a restart: the app starts itself again once the engine stopped.
pub static RESTART: AtomicBool = AtomicBool::new(false);

/// A `.crx` larger than this is refused unread (the largest in the store are some tens of MB).
const MAX_PACKAGE: usize = 64 << 20;
/// An archive that unpacks to more than this, or to more files, is refused.
const MAX_UNPACKED: usize = 128 << 20;
const MAX_FILES: usize = 10_000;
const MAX_MANIFEST: usize = 1 << 20;

/// Whether store extensions are checked for updates (ARCHITECTURE §12's off switch).
pub const UPDATES: Setting<bool> = Setting::new("extensions.checkUpdates");

/// The Chrome Web Store's update service, the one every Chromium browser asks (S5): store
/// packages and version checks (D87). ponytail: the address of a protocol, kept beside Google's
/// key below rather than in a pack; it moves to one if Google ever moves it.
const STORE: &str = "https://clients2.google.com/service/update2/crx";
/// SHA-256 of the key Google signs every Chrome Web Store package with (Chromium's
/// `kPublisherKeyHash`); compared with a real store package's ECDSA proof, 2026-11.
const PUBLISHER_KEY_HASH: [u8; 32] = [
    0x61, 0xf7, 0xf2, 0xa6, 0xbf, 0xcf, 0x74, 0xcd, 0x0b, 0xc1, 0xfe, 0x24, 0x97, 0xcc, 0x9b, 0x04,
    0x25, 0x4c, 0x65, 0x8f, 0x79, 0xf2, 0x14, 0x53, 0x92, 0x86, 0x7e, 0xa8, 0x36, 0x63, 0x67, 0xcf,
];
/// How often store extensions are checked for updates while Renegade runs.
const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// A package from the Chrome Web Store (Google's proof checked): it gets updates.
    Store,
    /// A `.crx`, checked and unpacked into the profile.
    Crx,
    /// A folder of the developer's, loaded where it is (developer mode).
    Unpacked,
}

/// One installed extension.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub source: Source,
    /// The folder the engine loads.
    pub path: PathBuf,
    pub permissions: Vec<String>,
    pub hosts: Vec<String>,
    pub update_url: Option<String>,
    /// Milliseconds since 1970.
    pub installed: u64,
    /// A newer version, unpacked, that asks for more than this one: held until the user agrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Update>,
    /// Its toolbar button stays in the address bar; otherwise it is behind the puzzle piece.
    #[serde(default)]
    pub pinned: bool,
}

/// An extension's toolbar button (its manifest's `action`), as the engine loaded it.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: String,
    pub title: String,
    /// Its popup page, inside the extension's folder.
    pub popup: Option<String>,
    /// Its icon, a file in the extension's folder.
    pub icon: Option<PathBuf>,
}

/// The size of icon the tray asks for first; a larger one is scaled down, a smaller one only
/// when there is nothing else.
const ICON_SIZE: u32 = 32;

/// The button `manifest` (the extension `id` named `name`, in `dir`) declares, if any. Every
/// path is checked to stay inside `dir`.
fn action_of(id: &str, name: &str, dir: &Path, manifest: &Value) -> Option<Action> {
    let action = manifest.get("action").filter(|a| a.is_object())?;
    let inside = |path: &str| safe_name(path.trim_start_matches('/')).ok();
    let icon = |icon: &Value| -> Option<String> {
        if let Some(path) = icon.as_str() {
            return inside(path);
        }
        let sizes = icon.as_object()?.iter();
        let sizes =
            sizes.filter_map(|(size, path)| Some((size.parse::<u32>().ok()?, path.as_str()?)));
        // The smallest at least ICON_SIZE, or else the largest.
        let best = sizes.min_by_key(|(size, _)| match *size >= ICON_SIZE {
            true => (0, *size),
            false => (1, u32::MAX - size),
        })?;
        inside(best.1)
    };
    let icon = icon(&action["default_icon"]).or_else(|| icon(&manifest["icons"]));
    let title = action["default_title"]
        .as_str()
        .filter(|t| !t.trim().is_empty());
    let title: String = title
        .unwrap_or(name)
        .chars()
        .filter(|c| !c.is_control())
        .take(75)
        .collect();
    Some(Action {
        id: id.to_owned(),
        title,
        popup: action["default_popup"].as_str().and_then(inside),
        icon: icon.map(|path| dir.join(path)),
    })
}

/// A store update, unpacked beside the version in use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub version: String,
    pub path: PathBuf,
    pub permissions: Vec<String>,
    pub hosts: Vec<String>,
}

impl Installed {
    /// What `update` asks for that this version does not.
    fn more(&self, update: &Update) -> Vec<String> {
        let new = |have: &[String], want: &[String]| -> Vec<String> {
            want.iter().filter(|p| !have.contains(p)).cloned().collect()
        };
        [
            new(&self.permissions, &update.permissions),
            new(&self.hosts, &update.hosts),
        ]
        .concat()
    }

    fn apply(&mut self, update: Update) {
        self.version = update.version;
        self.path = update.path;
        self.permissions = update.permissions;
        self.hosts = update.hosts;
        self.held = None;
    }
}

/// A download of ours in flight.
enum Fetch {
    /// The update check for every store extension.
    Check,
    /// The package of a store listing the user asked to add.
    Install(String),
    /// A newer version of an installed store extension.
    Update(String),
}

/// What a manifest says, once checked.
#[derive(Debug, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    pub hosts: Vec<String>,
    pub update_url: Option<String>,
    pub key: Option<String>,
}

/// A package or folder checked and waiting for the user's yes.
enum Pending {
    Crx {
        id: String,
        key: Vec<u8>,
        files: Vec<(String, Vec<u8>)>,
        manifest: Manifest,
        store: bool,
    },
    Folder {
        id: String,
        path: PathBuf,
        manifest: Manifest,
    },
}

#[derive(Default)]
pub struct Extensions {
    /// `profile/extensions`.
    dir: PathBuf,
    list: Vec<Installed>,
    /// The folders the engine was started with.
    loaded: Vec<PathBuf>,
    developer: bool,
    pending: Option<Pending>,
    /// Whether store extensions are checked for updates.
    updates: bool,
    /// When they were last checked, while running.
    checked: Option<std::time::Instant>,
    fetching: std::collections::HashMap<u64, Fetch>,
    /// What came of the last store listing the user asked to add, for the page.
    store: Option<Value>,
    /// The hash of the key whose proof marks a store package ([`PUBLISHER_KEY_HASH`]).
    publisher: Vec<u8>,
    /// The toolbar buttons of the extensions the engine was started with.
    actions: Vec<Action>,
    /// Their options pages: (id, the page's path inside its folder).
    options: Vec<(String, String)>,
    /// Each button's badge for the showing tab, as last read from its worker.
    badges: std::collections::HashMap<String, Value>,
    /// Scripts sent to extensions' workers: their DevTools id → the extension, and whether it
    /// was a click.
    asking: std::collections::HashMap<u64, (String, bool)>,
}

impl Extensions {
    /// The list as saved, with the folders of extensions no longer listed (removed, or older
    /// versions) deleted: the engine has not started, so nothing holds them.
    pub fn open(dir: PathBuf, saved: &str, developer: bool, updates: bool) -> Self {
        let list: Vec<Installed> = serde_json::from_str(saved).unwrap_or_default();
        let held = list.iter().filter_map(|e| e.held.as_ref());
        let kept: HashSet<&Path> = list
            .iter()
            .map(|e| e.path.as_path())
            .chain(held.map(|u| u.path.as_path()))
            .collect();
        for id in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            for version in std::fs::read_dir(id.path()).into_iter().flatten().flatten() {
                if !kept.contains(version.path().as_path()) {
                    let _ = std::fs::remove_dir_all(version.path());
                }
            }
            let _ = std::fs::remove_dir(id.path()); // only if empty
        }
        let mut extensions = Self {
            dir,
            list,
            developer,
            updates,
            publisher: PUBLISHER_KEY_HASH.to_vec(),
            ..Self::default()
        };
        extensions.loaded = extensions.folders();
        for e in (extensions.list.iter()).filter(|e| extensions.loaded.contains(&e.path)) {
            let data = std::fs::read(e.path.join("manifest.json")).unwrap_or_default();
            let Ok(manifest) = serde_json::from_slice::<Value>(strip_bom(&data)) else {
                continue;
            };
            extensions
                .actions
                .extend(action_of(&e.id, &e.name, &e.path, &manifest));
            extensions
                .options
                .extend(options_of(&manifest).map(|page| (e.id.clone(), page)));
        }
        extensions
    }

    /// The address bar's tray (docs/specs/extensions.md, UI): each running extension's button.
    pub fn tray(&self) -> Value {
        let pinned = |id: &str| self.list.iter().any(|e| e.id == id && e.pinned);
        (self.actions.iter())
            .map(|a| {
                json!({
                    "id": a.id,
                    "title": a.title,
                    "popup": a.popup.is_some(),
                    "icon": a.icon.is_some(),
                    "pinned": pinned(&a.id),
                    "badge": self.badges.get(&a.id),
                })
            })
            .collect()
    }

    /// The address of extension `id`'s popup, if it is running and has one.
    pub fn popup(&self, id: &str) -> Option<String> {
        let action = self.actions.iter().find(|a| a.id == id)?;
        Some(format!(
            "chrome-extension://{id}/{}",
            action.popup.as_ref()?
        ))
    }

    /// Reads every button's badge for the showing tab, `view`, from the extensions' workers.
    pub fn refresh(&mut self, engine: &dyn Engine, view: ViewId) {
        for action in &self.actions {
            let ask = engine.extension_worker(view, &action.id, &worker_script(false));
            self.asking.insert(ask, (action.id.clone(), false));
        }
    }

    /// A click on extension `id`'s button that has no popup: `chrome.action.onClicked` in its
    /// worker, for the showing tab, `view`.
    // ponytail: dispatched over DevTools, so Chrome's activeTab grant does not come with it.
    pub fn click(&mut self, engine: &dyn Engine, view: ViewId, id: &str) {
        if self.actions.iter().any(|a| a.id == id && a.popup.is_none()) {
            let ask = engine.extension_worker(view, id, &worker_script(true));
            self.asking.insert(ask, (id.to_owned(), true));
        }
    }

    /// A worker's answer: whether it was ours, and then whether the tray changed.
    pub fn worker_answered(&mut self, ask: u64, result: &Result<String, String>) -> Option<bool> {
        let (id, click) = self.asking.remove(&ask)?;
        let badge = match result {
            Ok(value) => serde_json::from_str(value).ok().and_then(|v| badge_of(&v)),
            Err(e) => {
                // The engine wakes a stopped worker (D116); one that still does not answer
                // keeps the badge it last showed, and a lost click is worth a warning.
                if click {
                    log::warn!("extension {id}: a click on its button reached no worker: {e}");
                } else {
                    log::debug!("extension {id}: its worker did not answer: {e}");
                }
                return Some(false);
            }
        };
        let before = self.badges.get(&id).cloned();
        match badge.clone() {
            Some(badge) => self.badges.insert(id.clone(), badge),
            None => self.badges.remove(&id),
        };
        Some(before != badge)
    }

    /// The address of extension `id`'s options page, if it is running and has one.
    pub fn options(&self, id: &str) -> Option<String> {
        let (_, page) = self.options.iter().find(|(e, _)| e == id)?;
        Some(format!("chrome-extension://{id}/{page}"))
    }

    /// Extension `id`'s button icon, for the tray: its type and bytes. Raster images only.
    pub fn icon(&self, id: &str) -> Option<(&'static str, Vec<u8>)> {
        let path = self.actions.iter().find(|a| a.id == id)?.icon.as_ref()?;
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            "ico" => "image/x-icon",
            _ => return None,
        };
        let data = std::fs::read(path)
            .ok()
            .filter(|d| d.len() <= MAX_MANIFEST)?;
        Some((mime, data))
    }

    /// Keeps extension `id`'s button in the address bar, or puts it behind the puzzle piece.
    pub fn pin(&mut self, id: &str, pinned: bool, store: &Writer) {
        if let Some(e) = self.list.iter_mut().find(|e| e.id == id) {
            e.pinned = pinned;
            self.saved(store);
        }
    }

    /// The folders of the enabled extensions that are still there.
    // ponytail: files are not checked again at each start (S5: Chrome's own content verification
    // does not run for these); add a hash list per folder if a tampered folder becomes a concern.
    pub fn folders(&self) -> Vec<PathBuf> {
        let enabled = self.list.iter().filter(|e| e.enabled);
        let present = enabled.filter(|e| {
            let there = e.path.join("manifest.json").is_file();
            if !there {
                log::warn!("extension {} is missing its folder; not loaded", e.id);
            }
            there
        });
        present.map(|e| e.path.clone()).collect()
    }

    /// Settings › Extensions. `None` for another page's command.
    pub fn settings_rpc(
        &mut self,
        command: &str,
        body: &Value,
        engine: &dyn Engine,
        store: &Writer,
    ) -> Option<Value> {
        let reply = match command {
            "extensions" => Ok(self.state()),
            "checkExtension" => self.check(body),
            "addFromStore" => self.add_from_store(body, engine),
            "installExtension" => self.install().map(|()| self.saved(store)),
            "setExtensionUpdates" => {
                self.updates = body["on"].as_bool().unwrap_or(false);
                store.set(UPDATES, &self.updates);
                Ok(self.state())
            }
            "checkExtensionUpdates" => {
                self.check_updates(engine);
                Ok(self.state())
            }
            "applyExtensionUpdate" => {
                let id = body["id"].as_str().unwrap_or_default();
                match self.list.iter_mut().find(|e| e.id == id) {
                    Some(e) if e.held.is_some() => {
                        let update = e.held.take().expect("just checked");
                        e.apply(update);
                        Ok(self.saved(store))
                    }
                    _ => Err(anyhow::anyhow!("no update is waiting for that extension")),
                }
            }
            "setExtension" => {
                let id = body["id"].as_str().unwrap_or_default();
                let on = body["enabled"].as_bool().unwrap_or(false);
                match self.list.iter_mut().find(|e| e.id == id) {
                    Some(e) => {
                        e.enabled = on;
                        Ok(self.saved(store))
                    }
                    None => Err(anyhow::anyhow!("that extension is not installed")),
                }
            }
            "removeExtension" => {
                let id = body["id"].as_str().unwrap_or_default();
                // The files go at the next start (`open`): the running engine may still read them.
                self.list.retain(|e| e.id != id);
                Ok(self.saved(store))
            }
            "setDeveloperMode" => {
                self.developer = body["on"].as_bool().unwrap_or(false);
                store.set(DEVELOPER_MODE, &self.developer);
                Ok(self.state())
            }
            "restartRenegade" => {
                RESTART.store(true, Ordering::Relaxed);
                engine.close_window();
                Ok(json!({ "ok": true }))
            }
            _ => return None,
        };
        Some(reply.unwrap_or_else(|e| json!({ "error": e.to_string() })))
    }

    fn state(&self) -> Value {
        let list: Vec<Value> = (self.list.iter())
            .map(|e| {
                let mut entry = json!(e);
                entry["asks"] = json!(plain(&e.permissions, &e.hosts));
                if let Some(held) = &e.held {
                    let more = |have: &[String], want: &[String]| -> Vec<String> {
                        want.iter().filter(|p| !have.contains(p)).cloned().collect()
                    };
                    entry["held"]["more"] = json!(plain(
                        &more(&e.permissions, &held.permissions),
                        &more(&e.hosts, &held.hosts),
                    ));
                }
                entry["options"] = json!(self.options.iter().any(|(id, _)| *id == e.id));
                entry
            })
            .collect();
        json!({
            "extensions": list,
            "developer": self.developer,
            "restart": self.folders() != self.loaded,
            "updates": self.updates,
            "busy": !self.fetching.is_empty(),
            "store": self.store,
        })
    }

    /// Store installs, the update check and its downloads (D87): whether the fetch `id` was ours.
    pub fn fetched(
        &mut self,
        engine: &dyn Engine,
        store: &Writer,
        id: u64,
        result: &Result<Vec<u8>, String>,
    ) -> bool {
        let Some(fetch) = self.fetching.remove(&id) else {
            return false;
        };
        let changed = match (fetch, result) {
            (Fetch::Check, Ok(body)) => {
                for (id, version) in store_answer(&String::from_utf8_lossy(body)) {
                    let newer = self.list.iter().any(|e| {
                        e.id == id
                            && e.source == Source::Store
                            && newer(&version, &e.version)
                            && e.held.as_ref().is_none_or(|h| newer(&version, &h.version))
                    });
                    if newer {
                        let fetch = engine.fetch(&package_url(&id));
                        self.fetching.insert(fetch, Fetch::Update(id));
                    }
                }
                false
            }
            (Fetch::Install(id), result) => {
                let checked = (result.as_ref())
                    .map_err(|e| anyhow::anyhow!("the store did not send it ({e})"))
                    .and_then(|bytes| self.check_crx(bytes, Some(&id)));
                self.store = Some(checked.unwrap_or_else(|e| json!({ "error": e.to_string() })));
                false
            }
            (Fetch::Update(id), Ok(bytes)) => match self.update(&id, bytes) {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("extension {id}: the update was not installed: {e}");
                    false
                }
            },
            (_, Err(e)) => {
                log::warn!("the extension update check failed: {e}");
                false
            }
        };
        if changed {
            self.saved(store);
        }
        true
    }

    /// At a page start: the update check, once a day.
    pub fn due(&mut self, engine: &dyn Engine) {
        if self.updates && self.checked.is_none_or(|t| t.elapsed() >= CHECK_EVERY) {
            self.check_updates(engine);
        }
    }

    /// Asks the store for the newest version of every store extension, in one request: their
    /// ids and versions, and the engine's Chromium version.
    fn check_updates(&mut self, engine: &dyn Engine) {
        self.checked = Some(std::time::Instant::now());
        let asked: String = (self.list.iter().filter(|e| e.source == Source::Store))
            .map(|e| format!("&x=id%3D{}%26v%3D{}%26uc", e.id, e.version))
            .collect();
        if asked.is_empty() || self.fetching.values().any(|f| matches!(f, Fetch::Check)) {
            return;
        }
        let url = format!(
            "{STORE}?response=updatecheck&acceptformat=crx3&prodversion={}{asked}",
            renegade_engine_cef::chrome_version()
        );
        self.fetching.insert(engine.fetch(&url), Fetch::Check);
    }

    /// Settings › Extensions › Add from the Chrome Web Store: a listing's address (or its id);
    /// the package is downloaded, then checked as [`check`](Self::check) does.
    fn add_from_store(&mut self, body: &Value, engine: &dyn Engine) -> Result<Value> {
        let id = listing_id(body["listing"].as_str().unwrap_or_default())
            .context("that is not a Chrome Web Store listing's address")?;
        self.pending = None;
        self.store = None;
        self.fetching.retain(|_, f| !matches!(f, Fetch::Install(_)));
        self.fetching
            .insert(engine.fetch(&package_url(&id)), Fetch::Install(id));
        Ok(self.state())
    }

    /// A newer store package of installed extension `id`: checked like an install, unpacked
    /// beside the version in use, and in use from the next start unless it asks for more.
    fn update(&mut self, id: &str, bytes: &[u8]) -> Result<()> {
        let (crx_id, key, archive, store) = read_crx(bytes, &self.publisher)?;
        ensure!(
            store && crx_id == id,
            "it is not that extension's store package"
        );
        let files = unzip(archive)?;
        let manifest = manifest_of(&files)?;
        let e = (self.list.iter_mut().find(|e| e.id == id)).context("no longer installed")?;
        ensure!(newer(&manifest.version, &e.version), "it is not newer");
        let path = self.dir.join(id).join(&manifest.version);
        write_unpacked(&path, &files, &key)?;
        let update = Update {
            version: manifest.version,
            path,
            permissions: manifest.permissions,
            hosts: manifest.hosts,
        };
        if e.more(&update).is_empty() {
            log::info!("extension {id} updated to {}", update.version);
            e.apply(update);
        } else {
            log::info!("extension {id} {} asks for more; held", update.version);
            e.held = Some(update);
        }
        Ok(())
    }

    fn saved(&self, store: &Writer) -> Value {
        store.set(EXTENSIONS, &json!(self.list).to_string());
        self.state()
    }

    /// Checks a `.crx` (`crx`: its bytes in base64) or a folder (`folder`, developer mode only)
    /// and keeps it for [`install`](Self::install). The answer is what the user is asked about.
    fn check(&mut self, body: &Value) -> Result<Value> {
        self.pending = None;
        if let Some(data) = body["crx"].as_str() {
            ensure!(
                data.len() <= MAX_PACKAGE / 3 * 4 + 4,
                "the file is too large"
            );
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .context("the file did not arrive whole")?;
            return self.check_crx(&bytes, None);
        }
        let folder = body["folder"].as_str().context("no package was given")?;
        ensure!(self.developer, "loading a folder needs developer mode");
        let path = PathBuf::from(folder.trim());
        ensure!(path.is_absolute(), "give the folder's full path");
        let read = |name: &str| {
            let file = path.join(name);
            let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            (size <= MAX_MANIFEST as u64)
                .then(|| std::fs::read(file).ok())
                .flatten()
        };
        let manifest = read("manifest.json").context("that folder has no manifest.json")?;
        let manifest = check_manifest(&manifest, read)?;
        let id = match &manifest.key {
            Some(key) => id_from_key(
                &base64::engine::general_purpose::STANDARD
                    .decode(key.split_whitespace().collect::<String>())
                    .context("the manifest's key is not base64")?,
            ),
            None => id_from_path(&path),
        };
        Ok(self.keep(Pending::Folder { id, path, manifest }))
    }

    /// Checks a `.crx`'s bytes, which must be the store package of `listing` if given, and keeps
    /// it for [`install`](Self::install).
    /// A downloaded `.crx`: the same question as for a file picked in Settings.
    pub fn check_file(&mut self, path: &Path) -> Value {
        self.pending = None;
        let checked = std::fs::metadata(path)
            .context("the file is gone")
            .and_then(|m| {
                ensure!(m.len() <= MAX_PACKAGE as u64, "the file is too large");
                std::fs::read(path).context("the file cannot be read")
            })
            .and_then(|bytes| self.check_crx(&bytes, None));
        checked.unwrap_or_else(|e| json!({ "error": e.to_string() }))
    }

    fn check_crx(&mut self, bytes: &[u8], listing: Option<&str>) -> Result<Value> {
        let (id, key, archive, store) = read_crx(bytes, &self.publisher)?;
        if let Some(listing) = listing {
            ensure!(store, "the package is not signed by the Chrome Web Store");
            ensure!(id == listing, "the store sent another extension");
        }
        let files = unzip(archive)?;
        let manifest = manifest_of(&files)?;
        Ok(self.keep(Pending::Crx {
            id,
            key,
            files,
            manifest,
            store,
        }))
    }

    /// Keeps `pending` for [`install`](Self::install); what the user is asked about.
    fn keep(&mut self, pending: Pending) -> Value {
        let (id, manifest) = match &pending {
            Pending::Crx { id, manifest, .. } | Pending::Folder { id, manifest, .. } => {
                (id, manifest)
            }
        };
        let summary = json!({
            "id": id,
            "name": manifest.name,
            "version": manifest.version,
            "asks": plain(&manifest.permissions, &manifest.hosts),
            "installed": self.list.iter().find(|e| e.id == *id).map(|e| &e.version),
        });
        self.pending = Some(pending);
        summary
    }

    /// Installs what [`check`](Self::check) kept.
    fn install(&mut self) -> Result<()> {
        let (id, source, path, manifest) = match self.pending.take() {
            None => bail!("nothing is waiting to be installed"),
            Some(Pending::Folder { id, path, manifest }) => (id, Source::Unpacked, path, manifest),
            Some(Pending::Crx {
                id,
                key,
                files,
                manifest,
                store,
            }) => {
                let path = self.dir.join(&id).join(&manifest.version);
                write_unpacked(&path, &files, &key)?;
                let source = if store { Source::Store } else { Source::Crx };
                (id, source, path, manifest)
            }
        };
        let installed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let pinned = self.list.iter().any(|e| e.id == id && e.pinned);
        self.list.retain(|e| e.id != id);
        self.list.push(Installed {
            id,
            name: manifest.name,
            version: manifest.version,
            enabled: true,
            source,
            path,
            permissions: manifest.permissions,
            hosts: manifest.hosts,
            update_url: manifest.update_url,
            installed,
            held: None,
            pinned,
        });
        self.store = None;
        Ok(())
    }
}

/// Writes `files` into `path` (a fresh folder beside it first, then swapped in), with the
/// developer key in `manifest.json` as `key`, so Chromium gives the extension its store id.
fn write_unpacked(path: &Path, files: &[(String, Vec<u8>)], key: &[u8]) -> Result<()> {
    let fresh = path.with_extension("new");
    let _ = std::fs::remove_dir_all(&fresh);
    for (name, data) in files {
        let file = fresh.join(name);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = if name == "manifest.json" {
            let mut manifest: Value = serde_json::from_slice(strip_bom(data))?;
            manifest["key"] = json!(base64::engine::general_purpose::STANDARD.encode(key));
            serde_json::to_vec_pretty(&manifest)?
        } else {
            data.clone()
        };
        std::fs::write(&file, data).with_context(|| format!("cannot write {name}"))?;
    }
    if path.exists() {
        std::fs::remove_dir_all(path).context("cannot replace the installed copy")?;
    }
    std::fs::rename(&fresh, path).context("cannot put the extension in place")?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// CRX3 (spike S5): "Cr24", version 3, the header's length, a CrxFileHeader protobuf, the zip.

/// The id, the developer's public key (SubjectPublicKeyInfo), the archive, and whether a proof is
/// by the key whose SHA-256 is `publisher` (the Chrome Web Store's), once every proof in the
/// header verifies and one of them is by the key the id names.
pub fn read_crx<'a>(data: &'a [u8], publisher: &[u8]) -> Result<(String, Vec<u8>, &'a [u8], bool)> {
    ensure!(data.len() <= MAX_PACKAGE, "the file is too large");
    ensure!(
        data.len() >= 12 && &data[..4] == b"Cr24" && data[4..8] == 3u32.to_le_bytes(),
        "not a Chrome extension package (CRX3)"
    );
    let header_len = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    let header = data
        .get(12..12 + header_len)
        .context("the package is cut short")?;
    let archive = &data[12 + header_len..];

    let mut proofs = Vec::new();
    let mut signed_data = None;
    for (field, value) in protobuf_fields(header)? {
        match field {
            2 => proofs.push((true, proof(value)?)),
            3 => proofs.push((false, proof(value)?)),
            10000 => signed_data = Some(value),
            _ => {}
        }
    }
    let signed_data = signed_data.context("the package is not signed")?;
    let crx_id = protobuf_fields(signed_data)?
        .into_iter()
        .find(|(f, _)| *f == 1)
        .map(|(_, v)| v)
        .filter(|v| v.len() == 16)
        .context("the package names no id")?;

    // What every proof signs.
    let mut message = b"CRX3 SignedData\x00".to_vec();
    message.extend((signed_data.len() as u32).to_le_bytes());
    message.extend(signed_data);
    message.extend(archive);

    let mut developer_key = None;
    let mut store = false;
    for (rsa, (key, signature)) in proofs {
        let algorithm: &dyn ring::signature::VerificationAlgorithm = if rsa {
            &ring::signature::RSA_PKCS1_2048_8192_SHA256
        } else {
            &ring::signature::ECDSA_P256_SHA256_ASN1
        };
        ring::signature::UnparsedPublicKey::new(algorithm, spki_key_bits(&key)?)
            .verify(&message, &signature)
            .ok()
            .context("the package's signature does not match its contents")?;
        let hash = ring::digest::digest(&ring::digest::SHA256, &key);
        store |= hash.as_ref() == publisher;
        if hash.as_ref()[..16] == *crx_id {
            developer_key = Some(key);
        }
    }
    let key = developer_key.context("the package is not signed by the key its id names")?;
    Ok((id_from_hash(crx_id), key, archive, store))
}

/// What the tray asks an extension's worker (S5): its badge for the showing tab, after
/// `chrome.action.onClicked` if `click`. The showing tab is the active one of the last focused
/// window, as for a popup (D88).
fn worker_script(click: bool) -> String {
    let click = if click {
        "chrome.action.onClicked.dispatch(tab);"
    } else {
        ""
    };
    format!(
        "(async () => {{ const [tab] = await chrome.tabs.query({{ active: true, lastFocusedWindow: true }}); \
         const of = tab ? {{ tabId: tab.id }} : {{}}; {click} \
         return {{ text: await chrome.action.getBadgeText(of), \
         color: await chrome.action.getBadgeBackgroundColor(of) }}; }})()"
    )
}

/// A badge as the tray shows it, from what a worker answered (the extension's own text: at most
/// four characters, no control characters; the colour as numbers). `None` for no badge.
fn badge_of(answer: &Value) -> Option<Value> {
    let text: String = (answer["text"].as_str()?.chars())
        .filter(|&c| !c.is_control() && !renegade_personas::is_format(c))
        .take(4)
        .collect();
    if text.trim().is_empty() {
        return None;
    }
    let channel = |i: usize| answer["color"][i].as_u64().filter(|&c| c <= 255);
    let color = match (channel(0), channel(1), channel(2), channel(3)) {
        (Some(r), Some(g), Some(b), Some(a)) => {
            format!("rgb({r} {g} {b} / {:.2})", a as f64 / 255.0)
        }
        _ => "rgb(80 80 80)".to_owned(),
    };
    Some(json!({ "text": text, "color": color }))
}

/// The options page `manifest` declares (`options_ui.page`, else `options_page`), checked to stay
/// inside its folder.
fn options_of(manifest: &Value) -> Option<String> {
    let page = manifest["options_ui"]["page"].as_str();
    let page = page.or_else(|| manifest["options_page"].as_str())?;
    safe_name(page.trim_start_matches('/')).ok()
}

// ---------------------------------------------------------------------------------------------
// What an extension asks for, in plain words (the permission prompt).

/// What `permissions` and `hosts` (from a checked manifest) let an extension do, in plain words,
/// as Chrome's prompt says it. Only names are read, never the extension's own text: a site is
/// shown only in plain characters, an unknown permission only if its name is letters and dots.
/// Permissions that let it do nothing the user would notice (storage, alarms, …) are left out,
/// as Chrome does.
pub fn plain(permissions: &[String], hosts: &[String]) -> Vec<String> {
    const ALL: &str = "Read and change everything on every website";
    let mut out: Vec<String> = Vec::new();
    let mut say = |line: String| {
        if !out.contains(&line) {
            out.push(line);
        }
    };
    let every = |h: &str| {
        matches!(
            h,
            "<all_urls>" | "*://*/*" | "http://*/*" | "https://*/*" | "file:///*"
        )
    };
    if hosts.iter().any(|h| every(h)) {
        say(ALL.into());
    } else if !hosts.is_empty() {
        let mut sites: Vec<&str> = Vec::new();
        for host in hosts {
            let site = host.split("://").nth(1).unwrap_or(host);
            let site = site.split('/').next().unwrap_or_default();
            let site = site.trim_start_matches("*.");
            let plain = !site.is_empty()
                && site.len() <= 100
                && (site.bytes()).all(|b| b.is_ascii_alphanumeric() || b".-:*".contains(&b));
            let site = if plain { site } else { "other sites" };
            if !sites.contains(&site) {
                sites.push(site);
            }
        }
        say(format!(
            "Read and change everything on {}",
            sites.join(", ")
        ));
    }
    let mut unknown = Vec::new();
    for permission in permissions {
        let line = match permission.as_str() {
            "tabs" | "webNavigation" => "Read your browsing history",
            "history" => "Read and change your browsing history",
            "topSites" => "Read the list of the sites you visit most",
            "sessions" => "Read your recently closed tabs",
            "bookmarks" => "Read and change your bookmarks",
            "readingList" => "Read and change your reading list",
            "downloads" | "downloads.open" | "downloads.ui" => "Manage your downloads",
            "cookies" => "Read and change cookies on the sites it can reach",
            "webRequest" | "webRequestBlocking" | "webRequestAuthProvider" => {
                "See and change what pages load, on the sites it can reach"
            }
            "declarativeNetRequest" | "declarativeNetRequestFeedback" => {
                "Block content on any page"
            }
            "userScripts" => "Run scripts of its own on the sites it can reach",
            "debugger" | "proxy" | "pageCapture" => ALL,
            "clipboardRead" => "Read what you copy",
            "clipboardWrite" => "Change what you copy",
            "geolocation" => "Know where you are",
            "desktopCapture" | "tabCapture" => "Record your screen and tabs",
            "management" => "Manage your other extensions",
            "nativeMessaging" => "Talk to programs installed on your computer",
            "privacy" | "contentSettings" => "Change your privacy settings for websites",
            "notifications" => "Show notifications",
            "identity" | "identity.email" => "Know your Google account",
            "system.cpu" | "system.memory" | "system.display" | "system.storage" => {
                "Read information about your computer"
            }
            "tabGroups" => "See and change your tab groups",
            "ttsEngine" => "Read everything spoken with synthesized speech",
            "storage"
            | "unlimitedStorage"
            | "alarms"
            | "contextMenus"
            | "activeTab"
            | "scripting"
            | "offscreen"
            | "sidePanel"
            | "idle"
            | "power"
            | "declarativeContent"
            | "declarativeNetRequestWithHostAccess"
            | "search"
            | "fontSettings"
            | "tts"
            | "favicon" => continue,
            other => {
                let named = other.len() <= 40
                    && (other.bytes()).all(|b| b.is_ascii_alphabetic() || b == b'.');
                let name = if named {
                    other
                } else {
                    "one with an unusual name"
                };
                if !unknown.contains(&name) {
                    unknown.push(name);
                }
                continue;
            }
        };
        say(line.into());
    }
    if !unknown.is_empty() {
        say(format!(
            "Use what Renegade cannot put in plain words: {}",
            unknown.join(", ")
        ));
    }
    out
}

/// The page agent's part on the Chrome Web Store: its Add to Chrome asks Renegade (D93).
pub const STORE_AGENT: &str = include_str!("store.js");

/// The extension id a page asked to install with the store's own button (`store.install`).
pub fn store_install(message: &str) -> Option<String> {
    let message: Value = serde_json::from_str(message).ok()?;
    let id = (message["t"] == "store.install").then(|| message["id"].as_str())??;
    listing_id(id)
}

/// The extension id of the Chrome Web Store listing at `url`, for the address bar's
/// **Add to Renegade** button.
pub fn store_listing(url: &str) -> Option<String> {
    // The store's own address, like its update service (D87): a protocol, not a site's quirks.
    let rest = url.strip_prefix("https://chromewebstore.google.com/detail/")?;
    listing_id(rest)
}

// ---------------------------------------------------------------------------------------------
// The Chrome Web Store (D87).

/// The download address of store extension `id`'s current package (it redirects to the file).
fn package_url(id: &str) -> String {
    format!(
        "{STORE}?response=redirect&acceptformat=crx3&prodversion={}&x=id%3D{id}%26uc",
        renegade_engine_cef::chrome_version()
    )
}

/// The extension id in a store listing's address (its last path segment), or an id alone.
fn listing_id(listing: &str) -> Option<String> {
    let path = listing.trim().split(['?', '#']).next()?;
    let id = path.trim_end_matches('/').rsplit('/').next()?;
    (id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))).then(|| id.to_owned())
}

/// The newer versions in the store's update answer (Omaha's `gupdate` XML): (id, version) for
/// each `<app>` whose `<updatecheck>` says `ok`. Read by hand: the answer is small and fixed,
/// and nothing in it is trusted, since the package it leads to is checked like any other.
fn store_answer(xml: &str) -> Vec<(String, String)> {
    let attribute = |tag: &str, name: &str| -> Option<String> {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        let len = tag[start..].find('"')?;
        Some(tag[start..start + len].to_owned())
    };
    let mut out = Vec::new();
    for app in xml.split("<app").skip(1) {
        let app = app.split("</app>").next().unwrap_or_default();
        let (Some(id), Some(check)) = (attribute(app, "appid"), app.split("<updatecheck").nth(1))
        else {
            continue;
        };
        let check = check.split('>').next().unwrap_or_default();
        if attribute(check, "status").as_deref() == Some("ok")
            && let Some(version) = attribute(check, "version")
        {
            out.push((id, version));
        }
    }
    out
}

/// Whether Chrome version `a` is newer than `b` (dotted numbers, missing parts zero).
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Option<Vec<u32>> {
        let mut parts: Vec<u32> = v
            .split('.')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        parts.resize(4, 0);
        Some(parts)
    };
    matches!((parts(a), parts(b)), (Some(a), Some(b)) if a > b)
}

/// An extension's id: the first 16 bytes of a SHA-256, in Chrome's `a`–`p` alphabet.
fn id_from_hash(hash: &[u8]) -> String {
    let nibbles = hash[..16].iter().flat_map(|b| [b >> 4, b & 15]);
    nibbles.map(|n| (b'a' + n) as char).collect()
}

/// The id Chromium gives an extension whose manifest has a `key`.
fn id_from_key(spki: &[u8]) -> String {
    id_from_hash(ring::digest::digest(&ring::digest::SHA256, spki).as_ref())
}

/// The id Chromium gives an unpacked extension without a `key`: from its folder's path, as
/// UTF-16 with the drive letter in capitals (`crx_file::id_util::GenerateIdForPath`).
// ⚠ Not yet compared with the id Chromium shows; only Renegade's list uses it so far.
fn id_from_path(path: &Path) -> String {
    let mut text: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
    if text.len() >= 2 && text[1] == u16::from(b':') && (b'a'..=b'z').any(|c| text[0] == c as u16) {
        text[0] -= 32;
    }
    let bytes: Vec<u8> = text.iter().flat_map(|c| c.to_le_bytes()).collect();
    id_from_hash(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref())
}

fn proof(bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let fields = protobuf_fields(bytes)?;
    let get = |n| {
        let found = fields.iter().find(|(f, _)| *f == n);
        found
            .map(|(_, v)| v.to_vec())
            .context("a proof is incomplete")
    };
    Ok((get(1)?, get(2)?))
}

/// Length-delimited fields of a protobuf message (the only kind CRX3 headers use).
fn protobuf_fields(mut buf: &[u8]) -> Result<Vec<(u64, &[u8])>> {
    fn varint(buf: &mut &[u8]) -> Result<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = buf.split_first().context("the header is cut short")?;
            *buf = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        bail!("the header is malformed")
    }
    let mut out = Vec::new();
    while !buf.is_empty() {
        let key = varint(&mut buf)?;
        ensure!(key & 7 == 2, "the header is malformed");
        let len = usize::try_from(varint(&mut buf)?)?;
        let value = buf.get(..len).context("the header is cut short")?;
        out.push((key >> 3, value));
        buf = &buf[len..];
    }
    Ok(out)
}

/// The key bits inside a SubjectPublicKeyInfo: SEQUENCE { SEQUENCE alg, BIT STRING key }.
fn spki_key_bits(spki: &[u8]) -> Result<&[u8]> {
    fn next(buf: &[u8]) -> Result<(u8, &[u8], &[u8])> {
        let short = || anyhow::anyhow!("a key in the package is malformed");
        let (&tag, rest) = buf.split_first().ok_or_else(short)?;
        let (&first, rest) = rest.split_first().ok_or_else(short)?;
        let (len, rest) = if first < 0x80 {
            (first as usize, rest)
        } else {
            let n = (first & 0x7f) as usize;
            ensure!(n <= 4, short());
            let bytes = rest.get(..n).ok_or_else(short)?;
            let len = bytes.iter().fold(0usize, |acc, &b| (acc << 8) | b as usize);
            (len, &rest[n..])
        };
        let content = rest.get(..len).ok_or_else(short)?;
        Ok((tag, content, &rest[len..]))
    }
    let (_, spki, _) = next(spki)?;
    let (_, _algorithm, rest) = next(spki)?;
    let (tag, bits, _) = next(rest)?;
    ensure!(
        tag == 0x03 && bits.first() == Some(&0),
        "a key in the package is malformed"
    );
    Ok(&bits[1..])
}

// ---------------------------------------------------------------------------------------------
// Zip, read from the central directory. Stored and deflated entries only, no zip64, no
// encryption: what the Chrome Web Store and Chrome's own packer write.

/// The archive's files, with checked relative paths (`/` separated), in archive order.
pub fn unzip(archive: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let u16_at = |at: usize| -> Result<usize> {
        let b = archive
            .get(at..at + 2)
            .context("the archive is cut short")?;
        Ok(u16::from_le_bytes([b[0], b[1]]) as usize)
    };
    let u32_at = |at: usize| -> Result<usize> {
        let b = archive
            .get(at..at + 4)
            .context("the archive is cut short")?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    // The end of central directory record: 22 bytes and a comment of up to 64 KB.
    let lowest = archive.len().saturating_sub(22 + 0xffff);
    let end = (lowest..=archive.len().saturating_sub(22))
        .rev()
        .find(|&at| archive[at..].starts_with(b"PK\x05\x06"))
        .context("not a zip archive")?;
    let count = u16_at(end + 10)?;
    let mut at = u32_at(end + 16)?;
    ensure!(count <= MAX_FILES, "the archive has too many files");

    let mut files = Vec::new();
    let mut names = HashSet::new();
    let mut total = 0usize;
    for _ in 0..count {
        ensure!(
            archive.get(at..at + 4) == Some(b"PK\x01\x02"),
            "the archive is malformed"
        );
        let flags = u16_at(at + 8)?;
        let method = u16_at(at + 10)?;
        let packed = u32_at(at + 20)?;
        let size = u32_at(at + 24)?;
        let name_len = u16_at(at + 28)?;
        let skip = name_len + u16_at(at + 30)? + u16_at(at + 32)?;
        let local = u32_at(at + 42)?;
        let name = archive
            .get(at + 46..at + 46 + name_len)
            .context("the archive is cut short")?;
        at += 46 + skip;
        let name = std::str::from_utf8(name).context("a file name in the archive is not UTF-8")?;
        if name.ends_with('/') {
            continue; // a folder: made with the files in it
        }
        ensure!(flags & 1 == 0, "the archive is encrypted");
        ensure!(
            packed != 0xffff_ffff && size != 0xffff_ffff,
            "the archive is too large"
        );
        let name = safe_name(name)?;
        ensure!(
            names.insert(name.to_lowercase()),
            "the archive names a file twice: {name}"
        );
        total += size;
        ensure!(total <= MAX_UNPACKED, "the archive unpacks too large");

        ensure!(
            archive.get(local..local + 4) == Some(b"PK\x03\x04"),
            "the archive is malformed"
        );
        let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
        let data = archive
            .get(start..start + packed)
            .context("the archive is cut short")?;
        let data = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size)
                .ok()
                .with_context(|| format!("{name} in the archive is damaged"))?,
            _ => bail!("{name} in the archive is compressed in a way Renegade does not read"),
        };
        ensure!(
            data.len() == size,
            "{name} in the archive is not the size it says"
        );
        files.push((name, data));
    }
    Ok(files)
}

/// `name` if it stays inside the folder it is unpacked into, on Windows too: no absolute path,
/// no `..`, no drive or stream (`:`), no backslash, no name Windows keeps for a device, no part
/// ending in a dot or space (Windows drops those, so two names could become one).
fn safe_name(name: &str) -> Result<String> {
    const DEVICES: &[&str] = &[
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    let bad = name.is_empty()
        || name.len() > 512
        || name.contains(['\\', ':', '\0'])
        || name.split('/').any(|part| {
            let stem = part.split('.').next().unwrap_or_default().to_lowercase();
            part.is_empty()
                || part == "."
                || part == ".."
                || part.ends_with(['.', ' '])
                || part.chars().any(char::is_control)
                || DEVICES.contains(&stem.trim_end())
        });
    ensure!(
        !bad,
        "the archive has a file name Renegade will not write: {name:?}"
    );
    Ok(name.to_owned())
}

// ---------------------------------------------------------------------------------------------
// The manifest.

fn strip_bom(data: &[u8]) -> &[u8] {
    data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data)
}

/// Checks `manifest.json`: its size, Manifest V3, a name and a version as Chrome takes them,
/// the permissions as lists of text. `read` gives another file of the extension, for a name
/// in `_locales`.
/// The checked manifest of an archive's files.
fn manifest_of(files: &[(String, Vec<u8>)]) -> Result<Manifest> {
    let manifest = files
        .iter()
        .find(|(name, _)| name == "manifest.json")
        .context("the package has no manifest.json")?;
    check_manifest(&manifest.1, |path| {
        files
            .iter()
            .find(|(n, _)| n == path)
            .map(|(_, d)| d.clone())
    })
}

pub fn check_manifest(data: &[u8], read: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Manifest> {
    ensure!(data.len() <= MAX_MANIFEST, "the manifest is too large");
    let manifest: Value = serde_json::from_slice(strip_bom(data))
        .ok()
        .filter(Value::is_object)
        .context("the manifest is not a JSON object")?;
    ensure!(
        manifest["manifest_version"] == 3,
        "only Manifest V3 extensions run: Chromium has removed Manifest V2"
    );
    let text = |field: &str| manifest[field].as_str().map(str::to_owned);
    let mut name = text("name")
        .filter(|n| !n.trim().is_empty())
        .context("the manifest has no name")?;
    if let Some(message) = name
        .strip_prefix("__MSG_")
        .and_then(|n| n.strip_suffix("__"))
    {
        let locale = text("default_locale").unwrap_or_default();
        ensure!(
            // A plain locale name: it becomes part of a path inside the extension's folder.
            !locale.is_empty()
                && locale.len() <= 16
                && locale
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "the manifest's default_locale is malformed"
        );
        let messages = read(&format!("_locales/{locale}/messages.json"))
            .and_then(|d| serde_json::from_slice::<Value>(strip_bom(&d)).ok());
        let found = messages.as_ref().and_then(|m| m.as_object()).and_then(|m| {
            let entry = m.iter().find(|(k, _)| k.eq_ignore_ascii_case(message));
            entry.and_then(|(_, v)| v["message"].as_str())
        });
        name = found.unwrap_or(&name).to_owned();
    }
    let name: String = name.chars().filter(|c| !c.is_control()).take(75).collect();
    let version = text("version").context("the manifest has no version")?;
    let parts: Vec<&str> = version.split('.').collect();
    ensure!(
        parts.len() <= 4
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && (p == &"0" || !p.starts_with('0'))
                    && p.parse::<u16>().is_ok()
            }),
        "the manifest's version is not one Chrome accepts: {version:?}"
    );
    let list = |field: &str| -> Result<Vec<String>> {
        match &manifest[field] {
            Value::Null => Ok(Vec::new()),
            Value::Array(items) => items
                .iter()
                .map(|i| i.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .with_context(|| format!("the manifest's {field} are not all text")),
            _ => bail!("the manifest's {field} are not a list"),
        }
    };
    let mut hosts = list("host_permissions")?;
    // Content scripts' matches give host access too.
    if let Some(scripts) = manifest["content_scripts"].as_array() {
        for matches in scripts.iter().filter_map(|s| s["matches"].as_array()) {
            for host in matches.iter().filter_map(Value::as_str) {
                if !hosts.iter().any(|h| h == host) {
                    hosts.push(host.to_owned());
                }
            }
        }
    }
    Ok(Manifest {
        name,
        version,
        permissions: list("permissions")?,
        hosts,
        update_url: text("update_url"),
        key: text("key"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

    /// The fixture extension's files (tests/fixtures/extensions/probe).
    fn probe() -> Vec<(String, Vec<u8>)> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/extensions/probe");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| f.unwrap())
            .map(|f| {
                (
                    f.file_name().into_string().unwrap(),
                    std::fs::read(f.path()).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }

    /// A zip of `files`, every other one deflated.
    fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (i, (name, data)) in files.iter().enumerate() {
            let (method, packed) = match i % 2 {
                0 => (0u16, data.clone()),
                _ => (8, miniz_oxide::deflate::compress_to_vec(data, 6)),
            };
            let mut common = Vec::new();
            common.extend(20u16.to_le_bytes()); // version needed
            common.extend(0u16.to_le_bytes()); // flags
            common.extend(method.to_le_bytes());
            common.extend([0; 8]); // time, date, crc (not checked)
            common.extend((packed.len() as u32).to_le_bytes());
            common.extend((data.len() as u32).to_le_bytes());
            common.extend((name.len() as u16).to_le_bytes());
            common.extend(0u16.to_le_bytes()); // extra
            directory.extend(b"PK\x01\x02");
            directory.extend(20u16.to_le_bytes()); // made by
            directory.extend(&common);
            directory.extend([0; 6]); // comment length, disk, internal attributes
            directory.extend([0; 4]); // external attributes
            directory.extend((out.len() as u32).to_le_bytes());
            directory.extend(name.as_bytes());
            out.extend(b"PK\x03\x04");
            out.extend(&common);
            out.extend(name.as_bytes());
            out.extend(&packed);
        }
        let start = out.len() as u32;
        out.extend(&directory);
        out.extend(b"PK\x05\x06");
        out.extend([0; 4]);
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((directory.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    fn field(number: u64, value: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for mut n in [(number << 3) | 2, value.len() as u64] {
            while n >= 0x80 {
                out.push((n as u8) | 0x80);
                n >>= 7;
            }
            out.push(n as u8);
        }
        out.extend(value);
        out
    }

    /// A CRX3 of `archive` signed with a new ECDSA key: (the package, its key's SPKI).
    fn crx(archive: &[u8]) -> (Vec<u8>, Vec<u8>) {
        crx_claiming(archive, None)
    }

    /// The same, its signed data naming `claimed` as its id if given.
    fn crx_claiming(archive: &[u8], claimed: Option<&[u8]>) -> (Vec<u8>, Vec<u8>) {
        let developer = key_pair();
        (signed(archive, claimed, &[&developer]), developer.1)
    }

    /// A new P-256 key pair and its SubjectPublicKeyInfo.
    fn key_pair() -> (EcdsaKeyPair, Vec<u8>) {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        // SubjectPublicKeyInfo for a P-256 key: the fixed prefix, then the point.
        let mut spki = vec![
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        spki.extend(pair.public_key().as_ref());
        (pair, spki)
    }

    /// A CRX3 of `archive` with a proof by each of `signers`, its id the first one's (or
    /// `claimed`).
    fn signed(
        archive: &[u8],
        claimed: Option<&[u8]>,
        signers: &[&(EcdsaKeyPair, Vec<u8>)],
    ) -> Vec<u8> {
        let rng = SystemRandom::new();
        let hash = ring::digest::digest(&ring::digest::SHA256, &signers[0].1);
        let signed_data = field(1, claimed.unwrap_or(&hash.as_ref()[..16]));
        let mut message = b"CRX3 SignedData\x00".to_vec();
        message.extend((signed_data.len() as u32).to_le_bytes());
        message.extend(&signed_data);
        message.extend(archive);
        let mut header = Vec::new();
        for (pair, spki) in signers {
            let signature = pair.sign(&rng, &message).unwrap();
            let proof = [field(1, spki), field(2, signature.as_ref())].concat();
            header.extend(field(3, &proof));
        }
        header.extend(field(10000, &signed_data));
        let mut out = b"Cr24".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend((header.len() as u32).to_le_bytes());
        out.extend(header);
        out.extend(archive);
        out
    }

    #[test]
    fn a_signed_crx_verifies_unpacks_and_keeps_its_id() {
        let (package, spki) = crx(&zip(&probe()));
        let (id, key, archive, store) = read_crx(&package, &[]).unwrap();
        assert!(!store);
        assert_eq!(key, spki);
        assert_eq!(id, id_from_key(&spki));
        assert!(id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b)));
        assert_eq!(unzip(archive).unwrap(), probe());

        let dir = std::env::temp_dir().join(format!("renegade-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut extensions = Extensions::open(dir.clone(), "", false, false);
        let data = base64::engine::general_purpose::STANDARD.encode(&package);
        let summary = extensions.check(&json!({ "crx": data })).unwrap();
        assert_eq!(summary["name"], "Renegade probe");
        assert_eq!(
            summary["asks"],
            json!(["Read and change everything on every website"])
        );
        extensions.install().unwrap();
        let folder = dir.join(&id).join("1.0");
        assert_eq!(extensions.folders(), std::slice::from_ref(&folder));
        assert_ne!(extensions.folders(), extensions.loaded, "restart to finish");
        // The key in the manifest gives Chromium the same id.
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(folder.join("manifest.json")).unwrap()).unwrap();
        let written = base64::engine::general_purpose::STANDARD
            .decode(manifest["key"].as_str().unwrap())
            .unwrap();
        assert_eq!(id_from_key(&written), id);

        // Removed: its files go at the next start.
        let saved = json!(extensions.list).to_string();
        extensions.list.clear();
        let reopened = Extensions::open(
            dir.clone(),
            &json!(extensions.list).to_string(),
            false,
            false,
        );
        assert!(reopened.folders().is_empty() && !dir.join(&id).exists());
        let kept = Extensions::open(dir.clone(), &saved, false, false);
        assert!(
            kept.folders().is_empty(),
            "the folder is gone, so nothing loads"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tampered_crx_is_refused() {
        let (mut package, _) = crx(&zip(&probe()));
        let last = package.len() - 30;
        package[last] ^= 1;
        let error = read_crx(&package, &[]).unwrap_err().to_string();
        assert!(error.contains("signature"), "{error}");
        assert!(read_crx(b"PK\x03\x04 a plain zip", &[]).is_err());
    }

    #[test]
    fn a_crx_signed_only_by_another_key_is_refused() {
        // Every signature is good, but no proof's key is the one the id names.
        let (package, _) = crx_claiming(&zip(&probe()), Some(&[7; 16]));
        let error = read_crx(&package, &[]).unwrap_err().to_string();
        assert!(error.contains("not signed by the key"), "{error}");
    }

    #[test]
    fn archive_names_that_leave_the_folder_are_refused() {
        for name in [
            "../evil.js",
            "a/../../evil.js",
            "/abs.js",
            "C:/x.js",
            "a\\b.js",
            "file.js:stream",
            "con.txt",
            "dir/Aux",
            "trailing. ",
            "a//b",
        ] {
            let archive = zip(&[(name.to_owned(), b"x".to_vec())]);
            assert!(unzip(&archive).is_err(), "{name}");
        }
        let twice = zip(&[("a.js".into(), vec![]), ("A.JS".into(), vec![])]);
        assert!(unzip(&twice).is_err());
        let fine = zip(&[("icons/16.png".into(), vec![1, 2, 3])]);
        assert_eq!(unzip(&fine).unwrap()[0].0, "icons/16.png");
    }

    #[test]
    fn a_zip_bomb_stops_at_the_size_it_declares() {
        let data = vec![0u8; 1 << 20];
        let mut archive = zip(&[("pad".into(), vec![]), ("big".into(), data)]);
        // Declare 1 KB for the 1 MB entry, in the central directory.
        let directory = archive
            .windows(4)
            .rposition(|w| w == b"PK\x01\x02")
            .unwrap();
        archive[directory + 24..directory + 28].copy_from_slice(&1024u32.to_le_bytes());
        assert!(unzip(&archive).is_err());
    }

    #[test]
    fn the_toolbar_button_is_read_from_the_manifest_and_stays_inside_the_folder() {
        let dir = Path::new("ext");
        let read = |manifest: Value| action_of("id", "Name", dir, &manifest);
        assert_eq!(read(json!({ "name": "x" })), None);
        let action = read(json!({
            "action": { "default_popup": "/popup.html", "default_icon": { "16": "a.png", "48": "b.png", "128": "c.png" } },
        }))
        .unwrap();
        assert_eq!(action.title, "Name");
        assert_eq!(action.popup.as_deref(), Some("popup.html"));
        assert_eq!(action.icon, Some(dir.join("b.png")));
        let action = read(json!({
            "action": { "default_title": "Go", "default_popup": "../x.html", "default_icon": "../i.png" },
            "icons": { "16": "small.png" },
        }))
        .unwrap();
        assert_eq!(action.title, "Go");
        assert_eq!(action.popup, None);
        // A path that leaves the folder is dropped: the extension's own icon instead.
        assert_eq!(action.icon, Some(dir.join("small.png")));
        let action =
            read(json!({ "action": {}, "icons": { "16": "s.png", "19": "m.png" } })).unwrap();
        assert_eq!(action.icon, Some(dir.join("m.png")));
    }

    #[test]
    fn manifests_are_checked() {
        let none = |_: &str| None;
        let ok = br#"{"manifest_version":3,"name":"A","version":"1.2.0.65535","permissions":["tabs"],"update_url":"https://u.example/x"}"#;
        let manifest = check_manifest(ok, none).unwrap();
        assert_eq!(manifest.version, "1.2.0.65535");
        assert_eq!(manifest.permissions, ["tabs"]);
        assert_eq!(manifest.update_url.as_deref(), Some("https://u.example/x"));
        for bad in [
            &br#"{"manifest_version":2,"name":"A","version":"1"}"#[..],
            br#"{"manifest_version":3,"version":"1"}"#,
            br#"{"manifest_version":3,"name":"A","version":"1.02"}"#,
            br#"{"manifest_version":3,"name":"A","version":"1.2.3.4.5"}"#,
            br#"{"manifest_version":3,"name":"A","version":"70000"}"#,
            br#"{"manifest_version":3,"name":"A","version":"1","permissions":[1]}"#,
            br#"{"manifest_version":3,"name":"A","version":"1","permissions":"tabs"}"#,
            br#"[]"#,
            b"not json",
        ] {
            assert!(
                check_manifest(bad, none).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        assert!(check_manifest(&vec![b' '; MAX_MANIFEST + 1], none).is_err());
        // A name from _locales.
        let localized =
            br#"{"manifest_version":3,"name":"__MSG_extName__","default_locale":"en","version":"1"}"#;
        let read = |path: &str| {
            (path == "_locales/en/messages.json")
                .then(|| br#"{"extname":{"message":"Localized"}}"#.to_vec())
        };
        assert_eq!(check_manifest(localized, read).unwrap().name, "Localized");
        for locale in ["..", "a/b", "C:x", "", "en..", "a\\b"] {
            let manifest = format!(
                r#"{{"manifest_version":3,"name":"__MSG_x__","default_locale":"{locale}","version":"1"}}"#
            );
            assert!(
                check_manifest(manifest.as_bytes(), none).is_err(),
                "{locale}"
            );
        }
    }

    #[test]
    fn an_unpacked_folder_needs_developer_mode_and_keeps_its_place() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/extensions/probe");
        let dir = std::path::absolute(dir).unwrap();
        let folder = json!({ "folder": dir.to_string_lossy() });
        let mut extensions =
            Extensions::open(std::env::temp_dir().join("renegade-none"), "", false, false);
        assert!(extensions.check(&folder).is_err());
        extensions.developer = true;
        let summary = extensions.check(&folder).unwrap();
        assert_eq!(summary["id"], id_from_path(&dir));
        extensions.install().unwrap();
        assert_eq!(extensions.folders(), [dir]);
        assert_eq!(extensions.list[0].source, Source::Unpacked);
    }

    #[test]
    fn the_path_id_capitalizes_the_drive_letter() {
        assert_eq!(
            id_from_path(Path::new("c:\\ext")),
            id_from_path(Path::new("C:\\ext"))
        );
        assert_ne!(
            id_from_path(Path::new("C:\\ext")),
            id_from_path(Path::new("C:\\other"))
        );
    }

    /// The probe extension at `version`, asking also for `more` permissions.
    fn probe_at(version: &str, more: &[&str]) -> Vec<u8> {
        let files: Vec<_> = probe()
            .into_iter()
            .map(|(name, data)| {
                if name != "manifest.json" {
                    return (name, data);
                }
                let mut manifest: Value = serde_json::from_slice(strip_bom(&data)).unwrap();
                manifest["version"] = json!(version);
                for p in more {
                    manifest["permissions"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(p));
                }
                (name, serde_json::to_vec(&manifest).unwrap())
            })
            .collect();
        zip(&files)
    }

    fn fetches(fake: &renegade_engine::FakeEngine) -> Vec<(u64, String)> {
        let calls = fake.take_calls().into_iter();
        let fetches = calls.filter_map(|call| match call {
            renegade_engine::Call::Fetch { id, url } => Some((id, url)),
            _ => None,
        });
        fetches.collect()
    }

    /// The store's recorded update answer, its first extension renamed `id` at `version`.
    fn update_answer(id: &str, version: &str) -> Vec<u8> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/extensions/store/updatecheck.xml");
        let answer = std::fs::read_to_string(fixture).unwrap();
        let answer = answer.replace("ddkjiahejlhfcafbddmgiahcphecmpfh", id);
        answer.replace("2026.1124.1811", version).into_bytes()
    }

    fn hash(spki: &[u8]) -> Vec<u8> {
        ring::digest::digest(&ring::digest::SHA256, spki)
            .as_ref()
            .to_vec()
    }

    #[test]
    fn the_stores_update_answer_is_read() {
        // Recorded: one update, one extension already current, one the store does not know.
        let id = "ddkjiahejlhfcafbddmgiahcphecmpfh";
        let answer = update_answer(id, "2026.1124.1811");
        assert_eq!(
            store_answer(&String::from_utf8(answer).unwrap()),
            [(id.to_owned(), "2026.1124.1811".to_owned())]
        );
        assert!(store_answer("<gupdate><app appid=\"x\"").is_empty());
    }

    #[test]
    fn listings_and_versions() {
        let id = "ddkjiahejlhfcafbddmgiahcphecmpfh";
        for listing in [
            "https://chromewebstore.google.com/detail/ublock-origin-lite/ddkjiahejlhfcafbddmgiahcphecmpfh",
            "https://chromewebstore.google.com/detail/ddkjiahejlhfcafbddmgiahcphecmpfh/?hl=en#x",
            " ddkjiahejlhfcafbddmgiahcphecmpfh ",
        ] {
            assert_eq!(listing_id(listing).as_deref(), Some(id), "{listing}");
        }
        for not in [
            "https://example.org/",
            "ddkjiahejlhfcafbddmgiahcphecmpfz",
            "",
        ] {
            assert_eq!(listing_id(not), None, "{not}");
        }
        assert!(newer("1.0.1", "1.0"));
        assert!(newer("2", "1.9.9.9"));
        assert!(!newer("1.0", "1"));
        assert!(!newer("1.0", "1.0.1"));
        assert!(!newer("1.x", "1.0"));
    }

    #[test]
    fn a_store_listing_installs_only_with_the_stores_proof_and_its_own_id() {
        let fake = renegade_engine::FakeEngine::new();
        let store = renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer();
        let dir = std::env::temp_dir().join(format!("renegade-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut extensions = Extensions::open(dir.clone(), "", false, false);
        let google = key_pair();
        extensions.publisher = hash(&google.1);
        let developer = key_pair();
        let id = id_from_key(&developer.1);
        let mut add = |package: Vec<u8>, listing: &str| -> Value {
            let address = format!("https://chromewebstore.google.com/detail/x/{listing}");
            let asked = json!({ "listing": address });
            let state = extensions.settings_rpc("addFromStore", &asked, &fake, &store);
            assert_eq!(state.unwrap()["busy"], true);
            let sent = fetches(&fake);
            assert_eq!(sent.len(), 1);
            assert!(sent[0].1.starts_with(STORE));
            assert!(sent[0].1.contains(&format!("id%3D{listing}%26uc")));
            assert!(extensions.fetched(&fake, &store, sent[0].0, &Ok(package)));
            extensions.state()["store"].clone()
        };

        // Without Google's proof, or another extension than the listing's: refused.
        let plain = signed(&probe_at("1.0", &[]), None, &[&developer]);
        let error = add(plain, &id)["error"].to_string();
        assert!(error.contains("Chrome Web Store"), "{error}");
        let package = signed(&probe_at("1.0", &[]), None, &[&developer, &google]);
        let error = add(package.clone(), &"a".repeat(32))["error"].to_string();
        assert!(error.contains("another"), "{error}");

        assert_eq!(add(package, &id)["name"], "Renegade probe");
        extensions.install().unwrap();
        assert_eq!(extensions.list[0].source, Source::Store);
        assert_eq!(extensions.list[0].path, dir.join(&id).join("1.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_updates_apply_or_wait_for_a_yes_when_they_ask_for_more() {
        let fake = renegade_engine::FakeEngine::new();
        let store = renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer();
        let dir = std::env::temp_dir().join(format!("renegade-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let google = key_pair();
        let developer = key_pair();
        let id = id_from_key(&developer.1);
        let mut extensions = Extensions::open(dir.clone(), "", false, true);
        extensions.publisher = hash(&google.1);
        let package = |version: &str, more: &[&str]| {
            signed(&probe_at(version, more), None, &[&developer, &google])
        };
        extensions.check_crx(&package("1.0", &[]), None).unwrap();
        extensions.install().unwrap();

        // The check names `version`; the downloads that follow.
        let check = |extensions: &mut Extensions, version: &str| -> Vec<(u64, String)> {
            extensions.checked = None;
            extensions.due(&fake);
            let check = fetches(&fake);
            assert_eq!(check.len(), 1);
            assert!(check[0].1.contains(&format!("&x=id%3D{id}%26v%3D")));
            let answer = Ok(update_answer(&id, version));
            assert!(extensions.fetched(&fake, &store, check[0].0, &answer));
            fetches(&fake)
        };
        let round = |extensions: &mut Extensions, version: &str, more: &[&str]| {
            let download = check(extensions, version);
            assert_eq!(download.len(), 1, "a download for {version}");
            let package = Ok(package(version, more));
            assert!(extensions.fetched(&fake, &store, download[0].0, &package));
            extensions.list[0].clone()
        };

        let updated = round(&mut extensions, "1.1", &[]);
        assert_eq!(updated.version, "1.1");
        assert_eq!(updated.path, dir.join(&id).join("1.1"));
        assert!(updated.held.is_none());

        let held = round(&mut extensions, "2.0", &["tabs"]);
        assert_eq!(held.version, "1.1", "held while it asks for more");
        let update = held.held.as_ref().unwrap();
        assert_eq!(update.version, "2.0");
        assert_eq!(held.more(update), ["tabs"]);
        assert!(
            check(&mut extensions, "2.0").is_empty(),
            "not downloaded twice"
        );

        // Kept at the next start, then applied on the yes.
        let saved = json!(extensions.list).to_string();
        let mut extensions = Extensions::open(dir.clone(), &saved, false, true);
        assert!(dir.join(&id).join("2.0").join("manifest.json").is_file());
        assert!(!dir.join(&id).join("1.0").exists(), "the old version went");
        let yes = json!({ "id": id });
        let state = extensions.settings_rpc("applyExtensionUpdate", &yes, &fake, &store);
        assert_eq!(state.unwrap()["extensions"][0]["version"], "2.0");
        assert_eq!(extensions.folders(), [dir.join(&id).join("2.0")]);

        // Off: no check at all.
        extensions.updates = false;
        extensions.checked = None;
        extensions.due(&fake);
        assert!(fetches(&fake).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn permissions_are_put_in_plain_words_from_their_names_only() {
        let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            plain(
                &strings(&[
                    "storage",
                    "tabs",
                    "webNavigation",
                    "cookies",
                    "fooBar",
                    "x<b>"
                ]),
                &strings(&[
                    "https://*.example.com/*",
                    "http://a.test/x",
                    "https://evil site/*"
                ]),
            ),
            strings(&[
                "Read and change everything on example.com, a.test, other sites",
                "Read your browsing history",
                "Read and change cookies on the sites it can reach",
                "Use what Renegade cannot put in plain words: fooBar, one with an unusual name",
            ])
        );
        assert_eq!(
            plain(&strings(&["debugger"]), &strings(&["<all_urls>"])),
            strings(&["Read and change everything on every website"])
        );
        assert!(plain(&strings(&["storage", "alarms"]), &[]).is_empty());
    }

    #[test]
    fn badges_are_kept_short_and_plain() {
        let badge = |v: Value| badge_of(&v);
        assert_eq!(
            badge(json!({ "text": "\u{202e}1\u{200b}2345", "color": [192, 48, 32, 255] })),
            Some(json!({ "text": "1234", "color": "rgb(192 48 32 / 1.00)" }))
        );
        assert_eq!(badge(json!({ "text": "", "color": [0, 0, 0, 0] })), None);
        assert_eq!(
            badge(json!({ "text": "a\nb", "color": "red" })),
            Some(json!({ "text": "ab", "color": "rgb(80 80 80)" }))
        );
        assert_eq!(badge(json!(null)), None);
    }

    #[test]
    fn the_stores_own_button_names_one_extension() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        let said = |m: Value| store_install(&m.to_string());
        assert_eq!(
            said(json!({ "t": "store.install", "id": id })).as_deref(),
            Some(id)
        );
        assert_eq!(said(json!({ "t": "store.install", "id": "notanid" })), None);
        assert_eq!(said(json!({ "t": "store.install" })), None);
        assert_eq!(said(json!({ "t": "vault.blur", "id": id })), None);
        assert_eq!(store_install("not json"), None);
    }

    #[test]
    fn store_listings_and_options_pages_are_found() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        let listing = format!("https://chromewebstore.google.com/detail/ublock-origin/{id}?hl=en");
        assert_eq!(store_listing(&listing).as_deref(), Some(id));
        assert_eq!(
            store_listing(&format!("https://example.org/detail/x/{id}")),
            None
        );
        assert_eq!(
            store_listing("https://chromewebstore.google.com/detail/x/notanid"),
            None
        );
        let options = |m: Value| options_of(&m);
        assert_eq!(
            options(json!({ "options_ui": { "page": "o.html" }, "options_page": "p.html" })),
            Some("o.html".into())
        );
        assert_eq!(
            options(json!({ "options_page": "/p.html" })),
            Some("p.html".into())
        );
        assert_eq!(options(json!({ "options_page": "../x.html" })), None);
        assert_eq!(options(json!({})), None);
    }

    #[test]
    fn a_button_without_a_popup_is_clicked_in_its_worker_and_badges_follow() {
        let fake = renegade_engine::FakeEngine::new();
        let action = |id: &str, popup: Option<&str>| Action {
            id: id.into(),
            title: id.into(),
            popup: popup.map(Into::into),
            icon: None,
        };
        let mut extensions = Extensions {
            actions: vec![action("a", None), action("b", Some("p.html"))],
            options: vec![("a".into(), "o.html".into())],
            ..Extensions::default()
        };
        let view = ViewId(7);
        let asked = |fake: &renegade_engine::FakeEngine| -> Vec<(u64, String, String)> {
            let calls = fake.take_calls().into_iter();
            let asked = calls.filter_map(|call| match call {
                renegade_engine::Call::ExtensionWorker {
                    id,
                    view: ViewId(7),
                    extension,
                    expression,
                } => Some((id, extension, expression)),
                _ => None,
            });
            asked.collect()
        };
        // A button with a popup opens it instead.
        extensions.click(&fake, view, "b");
        extensions.click(&fake, view, "a");
        let clicks = asked(&fake);
        assert_eq!(clicks.len(), 1);
        let (click, extension, expression) = &clicks[0];
        assert_eq!(extension, "a");
        assert!(expression.contains("chrome.action.onClicked.dispatch(tab)"));
        let answer = Ok(r#"{"text":"7","color":[0,0,0,255]}"#.to_owned());
        assert_eq!(extensions.worker_answered(*click, &answer), Some(true));
        assert_eq!(extensions.tray()[0]["badge"]["text"], "7");
        assert_eq!(
            extensions.worker_answered(*click, &answer),
            None,
            "answered once"
        );
        // A click no worker took (logged) changes nothing in the tray.
        extensions.click(&fake, view, "a");
        let (lost, ..) = asked(&fake)[0];
        let lost_answer = Err("the extension's worker is not running and did not start".into());
        assert_eq!(extensions.worker_answered(lost, &lost_answer), Some(false));
        assert_eq!(extensions.tray()[0]["badge"]["text"], "7");

        // Badges are read for every button; a worker that does not answer keeps its badge.
        extensions.refresh(&fake, view);
        let reads = asked(&fake);
        assert_eq!(reads.len(), 2);
        assert!(reads.iter().all(|(_, _, e)| !e.contains("dispatch")));
        let (a, b) = (reads[0].0, reads[1].0);
        assert_eq!(
            extensions.worker_answered(a, &Err("stopped".into())),
            Some(false)
        );
        assert_eq!(extensions.tray()[0]["badge"]["text"], "7");
        let none = Ok(r#"{"text":"","color":[0,0,0,0]}"#.to_owned());
        assert_eq!(extensions.worker_answered(b, &none), Some(false));
        assert_eq!(extensions.tray()[1]["badge"], Value::Null);

        assert_eq!(
            extensions.options("a").as_deref(),
            Some("chrome-extension://a/o.html")
        );
        assert_eq!(extensions.options("b"), None);
    }
}
