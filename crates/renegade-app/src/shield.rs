//! Shield as the app runs it (docs/specs/shield.md): which filter lists are on, downloading
//! them when they are due, and pausing Shield on a site. The verdicts come from
//! `renegade-shield`, asked on the engine's IO thread.

use renegade_engine::Engine;
use renegade_shield::{Compiler, ListInfo, Lists, Shield, check_list};
use renegade_store::{Setting, Writer};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

/// The lists the user switched on or off, as a JSON object (`{"easylist": false}`). A list not
/// named there is as its pack says.
pub const LISTS: Setting<String> = Setting::new("shield.lists");

/// How often a running browser looks for lists that are due, checked as pages load. A list
/// stays fresh twelve hours at least.
const CHECK_EVERY: Duration = Duration::from_secs(3600);

pub struct ShieldLists {
    /// Also held by the browser, for the IO thread.
    pub shield: Arc<Shield>,
    /// The `lists` pack.
    index: Vec<ListInfo>,
    choices: Map<String, Value>,
    files: Lists,
    compiler: Compiler,
    /// Downloads under way: fetch id → list id, and which of its addresses (0: the
    /// publisher's, then its mirrors).
    fetching: HashMap<u64, (String, usize)>,
    /// Why a list's last update failed, at every address: list id → the last reason.
    failed: HashMap<String, String>,
    /// Downloads done, saved with the next compile.
    fetched: Vec<(String, Vec<u8>)>,
    /// When each list was last downloaded in this run. Its copy reaches the disk only once the
    /// compiler thread saves it, so until then the disk still says it is due.
    downloaded: HashMap<String, Instant>,
    /// The engine does not hold the chosen lists as they are on disk.
    stale: bool,
    checked: Option<Instant>,
}

impl ShieldLists {
    /// Loads the engine compiled last time from `dir`, so Shield blocks from the first request
    /// of the first tab; `choices` is the saved [`LISTS`], `paused` the paused sites,
    /// `wall_loaders` the `shield-core` pack's `wall-loaders.txt`.
    pub fn open(
        dir: PathBuf,
        index: Vec<ListInfo>,
        choices: Option<String>,
        paused: Vec<String>,
        wall_loaders: &str,
    ) -> Self {
        let choices = choices
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        let files = Lists::new(dir).with_wall_loaders(wall_loaders);
        let enabled = enabled(&index, &choices);
        let started = Instant::now();
        let (engine, fresh) = files.cached(&enabled);
        match &engine {
            Some(_) => log::info!(
                "filter lists loaded in {} ms",
                started.elapsed().as_millis()
            ),
            None => log::info!("no compiled filter lists yet"),
        }
        // No lists wanted and none compiled: the empty engine is the right one.
        let stale = !fresh && !(engine.is_none() && enabled.is_empty());
        let shield = Arc::new(Shield::new(engine.unwrap_or_default(), paused));
        // Layer 3's rules (scriptlets, HTML filtering), read from the lists on disk: the cached
        // engine does not keep them apart.
        let on: Vec<ListInfo> = index
            .iter()
            .filter(|l| enabled.contains(&l.id))
            .cloned()
            .collect();
        shield.set_layer3_rules(files.layer3_rules(&on));
        let compiler = Compiler::start(shield.clone(), files.clone());
        Self {
            shield,
            index,
            choices,
            files,
            compiler,
            fetching: HashMap::new(),
            failed: HashMap::new(),
            fetched: Vec::new(),
            downloaded: HashMap::new(),
            stale,
            checked: None,
        }
    }

    /// Downloads the chosen lists that are due (ARCHITECTURE §12, "Filter list origins").
    /// Once they are in, or now if none is due, the engine is compiled again if anything
    /// changed.
    pub fn refresh(&mut self, engine: &impl Engine) {
        self.download(engine, false);
    }

    /// Downloads every chosen list now, fresh or not ("Update now" in Settings).
    pub fn update_now(&mut self, engine: &impl Engine) {
        self.download(engine, true);
    }

    fn download(&mut self, engine: &impl Engine, all: bool) {
        self.checked = Some(Instant::now());
        let now = SystemTime::now();
        for list in &self.index {
            let wanted = is_on(list, &self.choices);
            // One download per list at a time: not while one runs or waits to be saved, and,
            // unless all are asked for, not again within the hour.
            let busy = self.fetching.values().any(|(id, _)| *id == list.id)
                || self.fetched.iter().any(|(id, _)| *id == list.id);
            let recent = self
                .downloaded
                .get(&list.id)
                .is_some_and(|at| at.elapsed() < CHECK_EVERY);
            let due = all || (!recent && self.files.due(&list.id, now));
            if wanted && !busy && due {
                log::info!("downloading filter list {}", list.id);
                let id = engine.fetch(&list.urls[0]);
                self.fetching.insert(id, (list.id.clone(), 0));
            }
        }
        self.compile_if_done();
    }

    /// [`refresh`](Self::refresh) if the last one was more than an hour ago. Called as pages
    /// load, which saves a timer: a browser nobody uses needs no fresh lists.
    pub fn refresh_if_old(&mut self, engine: &impl Engine) {
        if self
            .checked
            .is_none_or(|checked| checked.elapsed() >= CHECK_EVERY)
        {
            self.refresh(engine);
        }
    }

    /// A fetch ended; it may be a list's. A failed one, or one that is not a filter list (a
    /// captive portal's page), goes on to the list's next mirror; when all have failed, the list
    /// is tried again at the next hourly check.
    pub fn fetched(&mut self, engine: &impl Engine, id: u64, result: Result<Vec<u8>, String>) {
        let Some((list, tried)) = self.fetching.remove(&id) else {
            return;
        };
        let result = result.and_then(|body| match check_list(&body) {
            Ok(()) => Ok(body),
            Err(e) => Err(e.to_string()),
        });
        match result {
            Ok(body) => {
                self.failed.remove(&list);
                self.downloaded.insert(list.clone(), Instant::now());
                self.fetched.push((list, body));
            }
            Err(e) => {
                let next = self
                    .index
                    .iter()
                    .find(|l| l.id == list)
                    .and_then(|l| l.urls.get(tried + 1));
                log::warn!(
                    "filter list {list} not downloaded from address {}: {e}",
                    tried + 1
                );
                match next {
                    Some(url) => {
                        self.fetching.insert(engine.fetch(url), (list, tried + 1));
                    }
                    None => {
                        self.failed.insert(list, e);
                    }
                }
            }
        }
        self.compile_if_done();
    }

    fn compile_if_done(&mut self) {
        if !self.fetching.is_empty() || (self.fetched.is_empty() && !self.stale) {
            return;
        }
        self.stale = false;
        let save = std::mem::take(&mut self.fetched);
        let chosen = self.index.iter().filter(|list| is_on(list, &self.choices));
        self.compiler.compile(chosen.cloned().collect(), save);
    }

    /// The user switched list `id` on or off. False for a list the pack does not have.
    pub fn choose(&mut self, engine: &impl Engine, store: &Writer, id: &str, on: bool) -> bool {
        if !self.index.iter().any(|list| list.id == id) {
            return false;
        }
        self.choices.insert(id.to_owned(), Value::Bool(on));
        store.set(LISTS, &Value::Object(self.choices.clone()).to_string());
        self.stale = true;
        self.refresh(engine);
        true
    }

    /// The lists for the settings page: each one's choice and state. `updated` is when its copy
    /// was downloaded, in seconds since 1970; `error` why its last update failed; `from` the
    /// publisher's host.
    pub fn json(&self) -> Value {
        self.index
            .iter()
            .map(|list| {
                let updated = self.files.updated(&list.id).and_then(|time| {
                    time.duration_since(SystemTime::UNIX_EPOCH)
                        .ok()
                        .map(|d| d.as_secs())
                });
                let from = list.urls[0].split('/').nth(2).unwrap_or_default();
                json!({
                    "id": list.id,
                    "name": list.name,
                    "on": is_on(list, &self.choices),
                    "from": from,
                    "updated": updated,
                    "updating": self.fetching.values().any(|(id, _)| *id == list.id),
                    "error": self.failed.get(&list.id),
                })
            })
            .collect()
    }

    /// The ids of the lists that are on.
    pub fn enabled(&self) -> Vec<String> {
        enabled(&self.index, &self.choices)
    }

    pub fn pause(&self, store: &Writer, site: &str, paused: bool) {
        self.shield.set_paused(site, paused);
        store.set_paused(site, paused);
    }
}

fn is_on(list: &ListInfo, choices: &Map<String, Value>) -> bool {
    choices
        .get(&list.id)
        .and_then(Value::as_bool)
        .unwrap_or(list.default)
}

fn enabled(index: &[ListInfo], choices: &Map<String, Value>) -> Vec<String> {
    index
        .iter()
        .filter(|list| is_on(list, choices))
        .map(|list| list.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use renegade_engine::{Call, FakeEngine, Request, ResourceKind, Verdict};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("renegade-app-shield-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn index() -> Vec<ListInfo> {
        renegade_shield::index(
            r#"{"lists": [
                {"id": "ads", "name": "Ads", "url": "https://lists.example/ads.txt", "default": true},
                {"id": "more", "name": "More", "url": "https://lists.example/more.txt"}
            ]}"#,
        )
        .unwrap()
    }

    fn script(url: &str) -> Request {
        Request {
            url: url.into(),
            method: "GET".into(),
            source: "https://news.example/".into(),
            page: "https://news.example/".into(),
            kind: ResourceKind::Script,
            ..Default::default()
        }
    }

    /// Waits for the compiler thread, within a bound.
    fn blocks_soon(shield: &Shield, url: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while shield.check(&script(url)) != Verdict::Block {
            assert!(Instant::now() < deadline, "{url} never blocked");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A pack with one list on and mirrors.
    fn mirrored() -> Vec<ListInfo> {
        renegade_shield::index(
            r#"{"lists": [
                {"id": "ads", "name": "Ads", "url": "https://lists.example/ads.txt",
                 "mirrors": ["https://mirror.example/ads.txt", "https://cdn.example/ads.txt"],
                 "default": true}
            ]}"#,
        )
        .unwrap()
    }

    fn fetches(fake: &FakeEngine) -> Vec<(u64, String)> {
        fake.take_calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Fetch { id, url } => Some((id, url)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn chosen_lists_are_downloaded_when_due_and_compiled_in() {
        let dir = TempDir::new("refresh");
        let fake = FakeEngine::new();
        let store = renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer();
        let mut lists = ShieldLists::open(dir.0.clone(), index(), None, Vec::new(), "");
        lists.refresh(&fake);
        // Only the list that is on by default.
        let asked = fetches(&fake);
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].1, "https://lists.example/ads.txt");
        // Asked again while the download runs: not fetched twice.
        lists.refresh(&fake);
        assert!(fetches(&fake).is_empty());
        lists.fetched(&fake, asked[0].0, Ok(b"||ads.example^\n".to_vec()));
        blocks_soon(&lists.shield, "https://ads.example/a.js");
        // Fresh now: nothing to download.
        lists.refresh(&fake);
        assert!(fetches(&fake).is_empty());

        // Switching the other list on downloads it, and the choice is kept.
        assert!(lists.choose(&fake, &store, "more", true));
        let asked = fetches(&fake);
        assert_eq!(asked.len(), 1);
        lists.fetched(&fake, asked[0].0, Ok(b"||more.example^\n".to_vec()));
        blocks_soon(&lists.shield, "https://more.example/a.js");
        let more = &lists.json()[1];
        assert_eq!((&more["id"], &more["on"]), (&json!("more"), &json!(true)));
        assert!(!lists.choose(&fake, &store, "nope", true));

        // Next start: the cached engine blocks from the first request, nothing is due.
        let choices = Some(r#"{"more": true}"#.to_owned());
        let mut again = ShieldLists::open(dir.0.clone(), index(), choices, Vec::new(), "");
        let ad = script("https://ads.example/a.js");
        assert_eq!(again.shield.check(&ad), Verdict::Block);
        assert_eq!(
            again.shield.check(&script("https://more.example/a.js")),
            Verdict::Block
        );
        again.refresh(&fake);
        assert!(fetches(&fake).is_empty());
    }

    #[test]
    fn a_failed_download_keeps_what_there_was() {
        let dir = TempDir::new("failed");
        let fake = FakeEngine::new();
        let mut lists = ShieldLists::open(dir.0.clone(), index(), None, Vec::new(), "");
        lists.refresh(&fake);
        let (id, _) = fetches(&fake)[0];
        lists.fetched(&fake, id, Err("offline".into()));
        // Not ours: ignored.
        lists.fetched(&fake, id + 100, Ok(b"||x.example^".to_vec()));
        assert_eq!(lists.json()[0]["error"], "offline");
        // Tried again at the next check.
        lists.refresh(&fake);
        assert_eq!(fetches(&fake).len(), 1);
    }

    #[test]
    fn a_failed_download_goes_on_to_the_mirrors_in_order() {
        let dir = TempDir::new("mirrors");
        let fake = FakeEngine::new();
        let mut lists = ShieldLists::open(dir.0.clone(), mirrored(), None, Vec::new(), "");
        lists.refresh(&fake);
        let (first, url) = fetches(&fake).remove(0);
        assert_eq!(url, "https://lists.example/ads.txt");
        assert_eq!(lists.json()[0]["updating"], true);
        lists.fetched(&fake, first, Err("HTTP status 503".into()));
        let (second, url) = fetches(&fake).remove(0);
        assert_eq!(url, "https://mirror.example/ads.txt");
        // A captive portal's page is no list: the next mirror.
        lists.fetched(
            &fake,
            second,
            Ok(b"<html>Sign in to the Wi-Fi</html>".to_vec()),
        );
        let (third, url) = fetches(&fake).remove(0);
        assert_eq!(url, "https://cdn.example/ads.txt");
        lists.fetched(&fake, third, Ok(b"||ads.example^\n".to_vec()));
        blocks_soon(&lists.shield, "https://ads.example/a.js");
        let state = &lists.json()[0];
        assert_eq!(
            (&state["updating"], &state["error"]),
            (&json!(false), &Value::Null)
        );
        assert_eq!(state["from"], "lists.example");
        // The compiler thread saved it.
        let deadline = Instant::now() + Duration::from_secs(10);
        while lists.json()[0]["updated"].is_null() {
            assert!(Instant::now() < deadline, "never saved");
            std::thread::sleep(Duration::from_millis(10));
        }

        // All addresses failing: the last reason is kept for Settings.
        lists.update_now(&fake);
        for reason in ["HTTP status 404", "timed out", "HTTP status 500"] {
            let (id, _) = fetches(&fake).remove(0);
            lists.fetched(&fake, id, Err(reason.into()));
        }
        assert!(fetches(&fake).is_empty());
        assert_eq!(lists.json()[0]["error"], "HTTP status 500");
    }

    #[test]
    fn a_list_is_downloaded_once_while_others_come_in() {
        let dir = TempDir::new("once");
        let fake = FakeEngine::new();
        let store = renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer();
        let mut lists = ShieldLists::open(dir.0.clone(), index(), None, Vec::new(), "");
        lists.refresh(&fake);
        let (ads, _) = fetches(&fake)[0];
        // Another list switched on while the first downloads.
        assert!(lists.choose(&fake, &store, "more", true));
        let (more, _) = fetches(&fake)[0];
        // The first is in, waiting for the second before anything is saved: not due again,
        // though its copy is not on disk yet.
        lists.fetched(&fake, ads, Ok(b"||ads.example^\n".to_vec()));
        lists.refresh(&fake);
        assert!(lists.choose(&fake, &store, "more", true));
        assert!(fetches(&fake).is_empty(), "nothing downloaded twice");
        // Both in, handed to the compiler: still not due while it saves them.
        lists.fetched(&fake, more, Ok(b"||more.example^\n".to_vec()));
        lists.refresh(&fake);
        assert!(fetches(&fake).is_empty());
        blocks_soon(&lists.shield, "https://more.example/a.js");
    }

    #[test]
    fn update_now_downloads_fresh_lists_too() {
        let dir = TempDir::new("now");
        let fake = FakeEngine::new();
        let mut lists = ShieldLists::open(dir.0.clone(), index(), None, Vec::new(), "");
        lists.refresh(&fake);
        let (id, _) = fetches(&fake)[0];
        lists.fetched(&fake, id, Ok(b"||ads.example^\n".to_vec()));
        blocks_soon(&lists.shield, "https://ads.example/a.js");
        lists.refresh(&fake);
        assert!(fetches(&fake).is_empty(), "fresh: not due");
        lists.update_now(&fake);
        assert_eq!(fetches(&fake).len(), 1, "only the list that is on");
    }
}
