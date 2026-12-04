//! Renegade's own updates (docs/specs/updater.md, Settings, D132): the release manifest and its
//! signature from the update source, checked against the update key, then, in an installed
//! copy, the files the plan needs, built into a new version beside the one running. The launcher
//! starts it at the next start; nothing is replaced while Renegade runs.
//!
//! Fetches go through the engine's network (no cookies), like the packs'. Hashing the files
//! installed and assembling the new version run on a thread of their own, never on the UI
//! thread; their results come back through the waker.

use renegade_engine::Engine;
use renegade_store::{Setting, Writer};
use renegade_updater::{
    install::{Install, LAUNCHER},
    public_key,
    release::{self, Expect, How, Plan, Release},
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// `auto` (the default): checked daily, downloaded and built at once. `notify`: checked, built
/// when the user says so. `off`: never asked (ARCHITECTURE §12's off switch).
pub const MODE: Setting<String> = Setting::new("updates.mode");
/// A fork's update source (a URL ending in `/`, the release tool's `--tree=yes` folders under
/// it), empty for Renegade's own.
pub const SOURCE: Setting<String> = Setting::new("updates.source");
/// The public key (PEM) that source's manifests are signed with, empty for Renegade's own.
pub const KEY: Setting<String> = Setting::new("updates.key");

/// Renegade's own update source: the GitHub releases of its repository (D169). The manifest and
/// its signature are the latest release's assets, `latest/download/<name>`; what the manifest
/// names is an asset of that version's release, `download/v<version>/<flat name>`. GitHub
/// redirects both to its asset host (`release-assets.githubusercontent.com`), and the engine's
/// fetch follows; the manifest's signature and hashes are what is trusted, not the host.
const BUILT_IN_SOURCE: &str = "https://github.com/Circuit-Biscuit/renegade/releases/";
const BUILT_IN_KEY: &str = include_str!("../../../packaging/signing/update-signing.pub.pem");
const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);
/// Fetch rounds for one update: what the plan names, then the full files of patches that
/// failed, once more for luck.
const ROUNDS: u32 = 3;
#[cfg(windows)]
const PLATFORM: &str = "windows-x64";
#[cfg(not(windows))]
const PLATFORM: &str = "unsupported";

enum Want {
    Manifest,
    Signature,
    Data(String),
}

/// What a worker thread hands back.
enum Done {
    Planned(Plan),
    /// The update was built (`Ok`), or not; the URLs it asked for that were not fetched.
    Built(Plan, Result<(), String>, Vec<String>),
}

/// The install folder Renegade runs from, when the launcher started it: it is then
/// `<install>/versions/<v>/renegade.exe`. `None` for a build run where it was built.
pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("RENEGADE_LAUNCHER")?;
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.parent()?.parent()?.to_path_buf();
    dir.join("current.json").is_file().then_some(dir)
}

#[derive(Default)]
pub struct Updates {
    mode: String,
    source: String,
    key: String,
    /// The install folder, when Renegade runs from one (started by the launcher).
    install: Option<PathBuf>,
    checked: Option<Instant>,
    /// One line for Settings: where the check stands.
    status: String,
    /// A newer release is built and starts at the next start.
    ready: Option<String>,
    fetching: HashMap<u64, Want>,
    manifest: Option<Vec<u8>>,
    signature: Option<Vec<u8>>,
    release: Option<Release>,
    plan: Option<Plan>,
    data: HashMap<String, Vec<u8>>,
    rounds: u32,
    worker: Option<Receiver<Done>>,
}

impl Updates {
    /// `install`: [`install_dir`], or a test's.
    pub fn new(mode: String, source: String, key: String, install: Option<PathBuf>) -> Self {
        Self {
            mode: if mode.is_empty() { "auto".into() } else { mode },
            source,
            key,
            install,
            checked: None,
            status: String::new(),
            ready: None,
            fetching: HashMap::new(),
            manifest: None,
            signature: None,
            release: None,
            plan: None,
            data: HashMap::new(),
            rounds: 0,
            worker: None,
        }
    }

    /// The launcher of the install Renegade runs from: what a restart starts, so that it starts
    /// the version built.
    pub fn launcher(&self) -> Option<PathBuf> {
        self.install.as_ref().map(|dir| dir.join("renegade.exe"))
    }

    /// Where the manifest is, with `.sig` its signature: the latest release's
    /// `update-manifest.json` for Renegade's own, `manifest.json` in an override's folders.
    fn manifest_url(&self, suffix: &str) -> String {
        match self.source.as_str() {
            "" => format!(
                "{BUILT_IN_SOURCE}latest/download/{}{suffix}",
                release::FLAT_MANIFEST
            ),
            source => format!("{source}manifest.json{suffix}"),
        }
    }

    /// Where `url`, a file the manifest of `version` names, is: in GitHub's flat release
    /// assets for Renegade's own, at its path for an override.
    fn data_url(&self, version: &str, url: &str) -> String {
        match self.source.as_str() {
            "" => format!(
                "{BUILT_IN_SOURCE}download/v{version}/{}",
                release::asset_name(url)
            ),
            source => format!("{source}{url}"),
        }
    }

    fn busy(&self) -> bool {
        !self.fetching.is_empty() || self.worker.is_some()
    }

    /// At a page start: the daily check.
    pub fn due(&mut self, engine: &dyn Engine) {
        if self.mode != "off" && self.checked.is_none_or(|t| t.elapsed() >= CHECK_EVERY) {
            self.check(engine);
        }
    }

    fn check(&mut self, engine: &dyn Engine) {
        self.checked = Some(Instant::now());
        if self.busy() || self.ready.is_some() {
            return;
        }
        (self.manifest, self.signature) = (None, None);
        self.status = "Checking…".into();
        // ponytail: a release published between these two fetches fails the signature check;
        // the next check takes it.
        let manifest = engine.fetch(&self.manifest_url(""));
        self.fetching.insert(manifest, Want::Manifest);
        let signature = engine.fetch(&self.manifest_url(".sig"));
        self.fetching.insert(signature, Want::Signature);
    }

    /// A fetch of ours that arrived. `false`: not ours.
    pub fn fetched(
        &mut self,
        engine: &dyn Engine,
        id: u64,
        result: &Result<Vec<u8>, String>,
    ) -> bool {
        let Some(want) = self.fetching.remove(&id) else {
            return false;
        };
        let bytes = match result {
            Ok(bytes) => bytes.clone(),
            Err(e) => {
                self.fetching.clear();
                self.status = format!("The update source did not answer ({e}).");
                log::warn!("update check: {e}");
                return true;
            }
        };
        match want {
            Want::Manifest => self.manifest = Some(bytes),
            Want::Signature => self.signature = Some(bytes),
            Want::Data(url) => {
                self.data.insert(url, bytes);
                if self.fetching.is_empty() {
                    self.build(engine);
                }
                return true;
            }
        }
        if let (Some(raw), Some(signature)) = (&self.manifest, &self.signature) {
            let checked = self.checked_release(raw, signature);
            (self.manifest, self.signature) = (None, None);
            match checked {
                Ok(Some(release)) => self.found(release, engine),
                Ok(None) => self.status = "Renegade is up to date.".into(),
                Err(e) => {
                    log::warn!("update check: {e}");
                    self.status = format!("The update was refused: {e}.");
                }
            }
        }
        true
    }

    fn checked_release(&self, raw: &[u8], signature: &[u8]) -> Result<Option<Release>, String> {
        let pem = if self.key.is_empty() {
            BUILT_IN_KEY
        } else {
            &self.key
        };
        let key = public_key(pem).map_err(|e| format!("the update key: {e}"))?;
        let expect = Expect {
            platform: PLATFORM,
            channel: "stable",
            version: env!("CARGO_PKG_VERSION"),
        };
        release::check(raw, signature, &[key], &expect).map_err(|e| e.to_string())
    }

    fn found(&mut self, release: Release, engine: &dyn Engine) {
        let version = release.version.clone();
        let Some(dir) = self.install.clone() else {
            self.status = format!(
                "Renegade {version} is out. This copy is not installed: get it from the installer."
            );
            return;
        };
        self.status = format!("Renegade {version} is out. Working out what to fetch…");
        let installed = Install::new(dir).version_dir(env!("CARGO_PKG_VERSION"));
        let planned = release.clone();
        self.release = Some(release);
        self.spawn(engine, move || {
            Done::Planned(release::plan(&planned, &installed, LAUNCHER))
        });
    }

    fn spawn(&mut self, engine: &dyn Engine, work: impl FnOnce() -> Done + Send + 'static) {
        let (send, receive) = channel();
        let waker = engine.waker();
        std::thread::spawn(move || {
            let _ = send.send(work());
            waker();
        });
        self.worker = Some(receive);
    }

    /// The engine woke the app: a worker may be done.
    pub fn woken(&mut self, engine: &dyn Engine) {
        let Some(done) = self.worker.as_ref().and_then(|w| w.try_recv().ok()) else {
            return;
        };
        self.worker = None;
        let version = self
            .release
            .as_ref()
            .map(|r| r.version.clone())
            .unwrap_or_default();
        match done {
            Done::Planned(plan) if plan.installer => {
                self.status = format!("Renegade {version} is out. It needs the installer.");
            }
            Done::Planned(plan) => {
                self.status = format!(
                    "Renegade {version} is out: {} to download.",
                    size(plan.download)
                );
                self.plan = Some(plan);
                self.rounds = 0;
                if self.mode == "auto" {
                    self.download(engine, None);
                }
            }
            Done::Built(_, Ok(()), _) => {
                log::info!("update {version} built");
                self.status = format!("Renegade {version} is ready. Restart to use it.");
                self.ready = Some(version);
                self.data.clear();
            }
            Done::Built(plan, Err(e), wanted) if !wanted.is_empty() && self.rounds < ROUNDS => {
                log::info!("update {version}: {e}; fetching {} more", wanted.len());
                self.plan = Some(plan);
                self.download(engine, Some(wanted));
            }
            Done::Built(_, Err(e), _) => {
                log::warn!("update {version} not built: {e}");
                self.status = format!("Renegade {version} was not installed: {e}.");
                self.data.clear();
            }
        }
    }

    /// Fetches `urls`, or what the plan names, then builds the update.
    fn download(&mut self, engine: &dyn Engine, urls: Option<Vec<String>>) {
        let (Some(release), Some(plan)) = (&self.release, &self.plan) else {
            return;
        };
        self.rounds += 1;
        let urls = urls.unwrap_or_else(|| wanted(release, plan));
        let version = release.version.clone();
        self.status = format!("Downloading Renegade {version}…");
        for url in urls {
            let id = engine.fetch(&self.data_url(&version, &url));
            self.fetching.insert(id, Want::Data(url));
        }
        if self.fetching.is_empty() {
            self.build(engine);
        }
    }

    /// Builds the new version in the install's staging folder, from what was fetched.
    fn build(&mut self, engine: &dyn Engine) {
        let (Some(dir), Some(release), Some(plan)) =
            (self.install.clone(), self.release.clone(), self.plan.take())
        else {
            return;
        };
        let data = std::mem::take(&mut self.data);
        self.spawn(engine, move || {
            let mut asked = Vec::new();
            let result = Install::new(dir).update(&release, &plan, |url| {
                data.get(url).cloned().ok_or_else(|| {
                    asked.push(url.to_owned());
                    renegade_updater::Error::Invalid(format!("{url} was not fetched"))
                })
            });
            Done::Built(plan, result.map_err(|e| e.to_string()), asked)
        });
    }

    pub fn state(&self) -> Value {
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "installed": self.install.is_some(),
            "mode": self.mode,
            "source": self.source,
            "key": self.key,
            "status": self.status,
            "busy": self.busy(),
            "ready": self.ready,
            "canInstall": self.plan.is_some() && !self.busy(),
        })
    }

    /// Settings › Updates. `None` for another page's command.
    pub fn settings_rpc(
        &mut self,
        command: &str,
        body: &Value,
        engine: &dyn Engine,
        store: &Writer,
    ) -> Option<Value> {
        match command {
            "updates" => {}
            "setUpdateMode" => {
                let mode = body["mode"].as_str().unwrap_or_default();
                if !["auto", "notify", "off"].contains(&mode) {
                    return Some(json!({ "error": "no such mode" }));
                }
                self.mode = mode.into();
                store.set(MODE, &self.mode);
            }
            "setUpdateSource" => {
                let source = body["source"].as_str().unwrap_or_default().trim();
                let key = body["key"].as_str().unwrap_or_default().trim();
                if let Err(e) = source_checked(source, key) {
                    return Some(json!({ "error": e }));
                }
                let source = match source.is_empty() || source.ends_with('/') {
                    true => source.to_owned(),
                    false => format!("{source}/"),
                };
                (self.source, self.key) = (source, key.to_owned());
                store.set(SOURCE, &self.source);
                store.set(KEY, &self.key);
                self.status.clear();
            }
            "checkUpdates" => self.check(engine),
            "installUpdate" => {
                if !self.busy() {
                    self.download(engine, None);
                }
            }
            _ => return None,
        }
        Some(self.state())
    }
}

/// A source and key a fork may set: both or neither, an `https` address (or a loopback one,
/// for testing), and a key that parses.
fn source_checked(source: &str, key: &str) -> Result<(), String> {
    if source.is_empty() != key.is_empty() {
        return Err("a source needs its key, and a key its source".into());
    }
    if source.is_empty() {
        return Ok(());
    }
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|l| {
            source
                .strip_prefix(l)
                .is_some_and(|r| r.is_empty() || r.starts_with([':', '/']))
        });
    if !source.starts_with("https://") && !loopback {
        return Err("the source must be an https address".into());
    }
    public_key(key)
        .map(|_| ())
        .map_err(|e| format!("the key: {e}"))
}

/// The URLs the plan fetches: each patch, and each file fetched whole.
fn wanted(release: &Release, plan: &Plan) -> Vec<String> {
    (release.files.iter().zip(&plan.steps))
        .filter_map(|(file, step)| match &step.how {
            How::Link(_) => None,
            How::Patch(_, patch) => Some(patch.url.clone()),
            How::Full => Some(file.full.url.clone()),
        })
        .collect()
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} kB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fork_s_source_needs_https_and_its_key() {
        assert!(source_checked("", "").is_ok());
        assert!(source_checked("https://updates.example/renegade/", BUILT_IN_KEY).is_ok());
        assert!(source_checked("http://127.0.0.1:8000/", BUILT_IN_KEY).is_ok());
        assert!(source_checked("http://localhost/", BUILT_IN_KEY).is_ok());
        assert!(source_checked("http://localhost.evil.example/", BUILT_IN_KEY).is_err());
        assert!(source_checked("http://updates.example/", BUILT_IN_KEY).is_err());
        assert!(source_checked("https://updates.example/", "").is_err());
        assert!(source_checked("", BUILT_IN_KEY).is_err());
        assert!(source_checked("https://updates.example/", "not a key").is_err());
    }

    /// A release `9.9.9` of one file, `a.txt`, signed by a key of the test's: its manifest, its
    /// signature, the key's PEM, and the full file's bytes.
    fn release(content: &[u8]) -> (Vec<u8>, Vec<u8>, String, Vec<u8>) {
        use base64::Engine as _;
        use ring::signature::{Ed25519KeyPair, KeyPair as _};
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        // SubjectPublicKeyInfo for Ed25519, then the key.
        let mut spki = vec![
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ];
        spki.extend_from_slice(pair.public_key().as_ref());
        let base64 = base64::engine::general_purpose::STANDARD.encode(spki);
        let pem = format!("-----BEGIN PUBLIC KEY-----\n{base64}\n-----END PUBLIC KEY-----\n");
        let mut full = Vec::new();
        renegade_updater::patch::compress(content, content.len() as u64, &mut full).unwrap();
        let hash = renegade_updater::hash;
        let manifest = json!({
            "schema": 1, "product": "renegade", "channel": "stable", "platform": PLATFORM,
            "version": "9.9.9", "released": "2026-12-01T10:00:00Z", "min_launcher": 1,
            "files": [{
                "path": "a.txt", "size": content.len(), "hash": hash(content),
                "full": { "url": "files/a.zst", "size": full.len(), "hash": hash(&full) },
                "patches": [],
            }],
            "installer": { "url": "setup.exe", "size": 1_000_000_000_u64, "hash": hash(b"setup") },
        });
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let signature = pair.sign(&manifest).as_ref().to_vec();
        (manifest, signature, pem, full)
    }

    fn fetches(fake: &renegade_engine::FakeEngine) -> Vec<(u64, String)> {
        let calls = fake.take_calls().into_iter();
        let fetches = calls.filter_map(|call| match call {
            renegade_engine::Call::Fetch { id, url } => Some((id, url)),
            _ => None,
        });
        fetches.collect()
    }

    /// Wakes `updates` until its worker is done, as the engine would.
    fn settle(updates: &mut Updates, fake: &renegade_engine::FakeEngine) {
        let start = Instant::now();
        while updates.worker.is_some() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the worker hangs"
            );
            std::thread::sleep(Duration::from_millis(10));
            updates.woken(fake);
        }
    }

    #[test]
    fn an_update_is_checked_fetched_and_built_beside_the_version_running() {
        let fake = renegade_engine::FakeEngine::new();
        let store = renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer();
        let dir = std::env::temp_dir().join(format!("renegade-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let running = env!("CARGO_PKG_VERSION");
        let installed = dir.join("versions").join(running);
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join("a.txt"), "old").unwrap();
        let current = format!(r#"{{"version":"{running}"}}"#);
        std::fs::write(dir.join("current.json"), current).unwrap();
        let (manifest, signature, pem, full) = release(b"new contents");
        let rpc = |updates: &mut Updates, command: &str, body: Value| {
            updates.settings_rpc(command, &body, &fake, &store).unwrap()
        };

        // No override: Renegade's own, the latest GitHub release.
        let mut updates = Updates::new(
            String::new(),
            String::new(),
            String::new(),
            Some(dir.clone()),
        );
        updates.due(&fake);
        let sent = fetches(&fake);
        let latest = "https://github.com/Circuit-Biscuit/renegade/releases/latest/download/";
        assert_eq!(sent[0].1, format!("{latest}update-manifest.json"));
        assert_eq!(sent[1].1, format!("{latest}update-manifest.json.sig"));
        assert!(updates.fetched(&fake, sent[0].0, &Err("HTTP status 404".into())));
        assert_eq!(updates.state()["mode"], "auto");

        // A source with another key than the one that signed: refused.
        let set = json!({ "source": "http://127.0.0.1:8000", "key": BUILT_IN_KEY });
        rpc(&mut updates, "setUpdateSource", set);
        rpc(&mut updates, "checkUpdates", json!({}));
        let sent = fetches(&fake);
        assert_eq!(sent[0].1, "http://127.0.0.1:8000/manifest.json");
        assert_eq!(sent[1].1, "http://127.0.0.1:8000/manifest.json.sig");
        assert!(updates.fetched(&fake, sent[0].0, &Ok(manifest.clone())));
        assert!(updates.fetched(&fake, sent[1].0, &Ok(signature.clone())));
        let status = updates.state()["status"].as_str().unwrap().to_owned();
        assert!(status.starts_with("The update was refused"), "{status}");

        // Its own key: found, planned, fetched and built, at once in `auto`.
        let set = json!({ "source": "http://127.0.0.1:8000/", "key": pem });
        rpc(&mut updates, "setUpdateSource", set);
        rpc(&mut updates, "checkUpdates", json!({}));
        let sent = fetches(&fake);
        updates.fetched(&fake, sent[0].0, &Ok(manifest));
        updates.fetched(&fake, sent[1].0, &Ok(signature));
        settle(&mut updates, &fake);
        let sent = fetches(&fake);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1, "http://127.0.0.1:8000/files/a.zst");
        updates.fetched(&fake, sent[0].0, &Ok(full));
        settle(&mut updates, &fake);
        assert_eq!(updates.state()["ready"], "9.9.9");
        let built = std::fs::read(dir.join("versions/9.9.9/a.txt")).unwrap();
        assert_eq!(built, b"new contents");
        let current = std::fs::read_to_string(dir.join("current.json")).unwrap();
        assert!(current.contains("9.9.9") && current.contains(running));
        // Ready: nothing more is asked until the restart.
        rpc(&mut updates, "checkUpdates", json!({}));
        assert!(fetches(&fake).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renegade_s_own_files_are_its_release_s_flat_assets_and_an_override_s_are_paths() {
        let own = Updates::new(String::new(), String::new(), String::new(), None);
        assert_eq!(
            own.data_url("0.1.1", "files/ab12.zst"),
            "https://github.com/Circuit-Biscuit/renegade/releases/download/v0.1.1/update__files__ab12.zst"
        );
        assert_eq!(
            own.data_url("0.1.1", "patches/aa-bb.zst"),
            "https://github.com/Circuit-Biscuit/renegade/releases/download/v0.1.1/update__patches__aa-bb.zst"
        );
        let fork = Updates::new(
            String::new(),
            "https://updates.example/".into(),
            BUILT_IN_KEY.into(),
            None,
        );
        assert_eq!(
            fork.manifest_url(""),
            "https://updates.example/manifest.json"
        );
        assert_eq!(
            fork.data_url("0.1.1", "files/ab12.zst"),
            "https://updates.example/files/ab12.zst"
        );
    }

    #[test]
    fn off_asks_nothing_and_a_mode_must_be_known() {
        let fake = renegade_engine::FakeEngine::new();
        let store = renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer();
        let source = "https://updates.example/".to_owned();
        let mut updates = Updates::new("off".into(), source, BUILT_IN_KEY.into(), None);
        updates.due(&fake);
        assert!(fetches(&fake).is_empty());
        let bad = json!({ "mode": "sometimes" });
        let bad = updates.settings_rpc("setUpdateMode", &bad, &fake, &store);
        assert!(bad.unwrap()["error"].is_string());
        let auto = json!({ "mode": "auto" });
        updates.settings_rpc("setUpdateMode", &auto, &fake, &store);
        updates.due(&fake);
        assert_eq!(fetches(&fake).len(), 2);
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size(1), "1 kB");
        assert_eq!(size(48_211), "49 kB");
        assert_eq!(size(96_414_051), "96.4 MB");
    }
}
