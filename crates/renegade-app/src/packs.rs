//! The packs channel (docs/specs/updater.md, "Packs"): the data Shield, Cookie Monster and the
//! address bar work from, as signed packs. Each pack is read from the version installed in the
//! profile, or from the seed copy built into the app; a version that fails to load is rolled
//! back. New versions are fetched through the engine's network (D22), checked against the pack
//! key compiled in, installed, and applied: Shield's data and the site fixes at once, the rest
//! from the next start.

use anyhow::{Context, Result, bail};
use renegade_engine::Engine;
use renegade_recipes::{Limits, Origin, validate};
use renegade_shield::{Shield, Unwrap};
use renegade_store::{Setting, Writer};
use renegade_updater::{Installed, Manifest, hash, verify};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    time::{Duration, Instant},
};

/// Whether packs are updated from the packs source (ARCHITECTURE §12, "Pack manifests and
/// files"). On unless switched off in Settings › Shield.
pub const UPDATES: Setting<bool> = Setting::new("packs.updates");

/// Where packs come from: the public packs repository's `main` branch, one folder per pack
/// (`<name>/manifest.json`, its `.sig` and its files), as ARCHITECTURE §12's row names it (D168).
/// `--packs-source=<URL>` points a run elsewhere: a local server, for a check.
pub const SOURCE: Option<&str> =
    Some("https://raw.githubusercontent.com/Circuit-Biscuit/renegade-packs/main/");

/// The pack signing key's public half (SECURITY.md), compiled in.
const KEY: &str = include_str!("../../../packaging/signing/pack-signing.pub.pem");

/// How often a running browser asks for new versions, checked as pages load.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// A seed copy: the pack's name, the packs repository's version it is, and its files by name.
type Seed = (&'static str, u64, &'static [(&'static str, &'static str)]);

/// The seed copies (`packs/`), built in so the first run works offline: every file the app reads
/// from each pack, and the version of the packs repository whose files they are. Only a newer
/// version is ever fetched or used, so an older signed one cannot be played back. When the seed
/// copies are refreshed from the packs repository, their version goes with them.
/// (`shield-core`'s `scriptlets.json` is not here: the renderer reads its built-in copy, D28,
/// until it travels with the page rules.)
const SEEDS: &[Seed] = &[
    (
        "search",
        1,
        &[(
            "engines.json",
            include_str!("../../../packs/search/engines.json"),
        )],
    ),
    (
        "lists",
        1,
        &[(
            "lists.json",
            include_str!("../../../packs/lists/lists.json"),
        )],
    ),
    (
        "shield-core",
        2,
        &[
            (
                "heuristics.json",
                include_str!("../../../packs/shield-core/heuristics.json"),
            ),
            (
                "integrity.txt",
                include_str!("../../../packs/shield-core/integrity.txt"),
            ),
            (
                "owners.json",
                include_str!("../../../packs/shield-core/owners.json"),
            ),
            (
                "params.txt",
                include_str!("../../../packs/shield-core/params.txt"),
            ),
            (
                "recipe-limits.json",
                include_str!("../../../packs/shield-core/recipe-limits.json"),
            ),
            (
                "sponsored.txt",
                include_str!("../../../packs/shield-core/sponsored.txt"),
            ),
            (
                "sponsorblock.json",
                include_str!("../../../packs/shield-core/sponsorblock.json"),
            ),
            (
                "stand-ins.json",
                include_str!("../../../packs/shield-core/stand-ins.json"),
            ),
            (
                "unwrap.json",
                include_str!("../../../packs/shield-core/unwrap.json"),
            ),
            (
                "wall-loaders.txt",
                include_str!("../../../packs/shield-core/wall-loaders.txt"),
            ),
            (
                "walls.json",
                include_str!("../../../packs/shield-core/walls.json"),
            ),
        ],
    ),
    (
        "consent",
        1,
        &[
            (
                "autoconsent.js",
                include_str!("../../../packs/consent/autoconsent.js"),
            ),
            (
                "consent.json",
                include_str!("../../../packs/consent/consent.json"),
            ),
            (
                "rules.json",
                include_str!("../../../packs/consent/rules.json"),
            ),
        ],
    ),
    (
        "destinations",
        1,
        &[(
            "destinations.json",
            include_str!("../../../packs/destinations/destinations.json"),
        )],
    ),
    (
        "sites",
        2,
        &[(
            "youtube.json",
            include_str!("../../../packs/sites/youtube.json"),
        )],
    ),
    (
        "models",
        1,
        &[(
            "models.json",
            include_str!("../../../packs/models/models.json"),
        )],
    ),
    // Chromium's certificate revocation list (D150): Google's CRLSet as `scripts/crlset.py`
    // writes it. The seed copy is as old as the build; it still revokes what it lists once
    // expired (S10).
    (
        "crlset",
        1,
        &[(
            "crl-set.b64",
            include_str!("../../../packs/crlset/crl-set.b64"),
        )],
    ),
    (
        "nudges",
        1,
        &[(
            "nudges.json",
            include_str!("../../../packs/nudges/nudges.json"),
        )],
    ),
    // The page translator's languages, and the on-device translator's engine and models (D177).
    (
        "translate",
        2,
        &[
            (
                "translate.json",
                include_str!("../../../packs/translate/translate.json"),
            ),
            (
                "models.json",
                include_str!("../../../packs/translate/models.json"),
            ),
            (
                "bergamot-translator.js",
                include_str!("../../../packs/translate/bergamot-translator.js"),
            ),
        ],
    ),
];

/// A pack's files, by name, as text.
pub type Files = BTreeMap<String, String>;

/// File `path` of a pack.
pub fn file<'a>(files: &'a Files, path: &str) -> Result<&'a str> {
    files
        .get(path)
        .map(String::as_str)
        .with_context(|| format!("{path} is missing"))
}

fn seed(name: &str) -> Option<Files> {
    let (_, _, files) = SEEDS.iter().find(|(n, _, _)| *n == name)?;
    Some(
        files
            .iter()
            .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
            .collect(),
    )
}

/// The packs repository's version that the seed copy of `name` is.
fn seed_version(name: &str) -> u64 {
    let seed = SEEDS.iter().find(|(n, _, _)| *n == name);
    seed.map_or(0, |(_, version, _)| *version)
}

/// A pack on its way in: what has come, by file name, and its manifest once checked.
#[derive(Default)]
struct Fetch {
    got: BTreeMap<String, Vec<u8>>,
    manifest: Option<Manifest>,
    waiting: usize,
}

pub struct Packs {
    installed: Installed,
    keys: Vec<[u8; 32]>,
    source: Option<String>,
    on: bool,
    /// Downloads under way: fetch id → pack and file name.
    fetching: HashMap<u64, (String, String)>,
    pending: HashMap<String, Fetch>,
    /// Why a pack's last check or load failed.
    errors: BTreeMap<String, String>,
    checked: Option<Instant>,
}

impl Packs {
    /// The packs installed in `dir`, checked against the compiled-in key; new versions come from
    /// `source` while `on`.
    pub fn open(dir: PathBuf, source: Option<String>, on: bool) -> Result<Self> {
        let key = renegade_updater::public_key(KEY).context("the pack key")?;
        Ok(Self::with_keys(dir, vec![key], source, on))
    }

    fn with_keys(dir: PathBuf, keys: Vec<[u8; 32]>, source: Option<String>, on: bool) -> Self {
        Self {
            installed: Installed::new(dir),
            keys,
            source,
            on,
            fetching: HashMap::new(),
            pending: HashMap::new(),
            errors: BTreeMap::new(),
            checked: None,
        }
    }

    /// Pack `name` as `parse` reads it: the version in use, or the seed copy. A version that
    /// fails (a file missing or unreadable, or refused by `parse`) is rolled back, and the one
    /// before it tried, down to the seed copy, which must not fail.
    pub fn load<T>(&mut self, name: &str, parse: impl Fn(&Files) -> Result<T>) -> Result<T> {
        loop {
            let files = self
                .newer_than_seed(name)
                .and_then(|_| self.installed.files(name));
            let Some(files) = files else {
                let seed = seed(name).with_context(|| format!("no pack {name}"))?;
                return parse(&seed).with_context(|| format!("the {name} pack built in"));
            };
            let version = self.installed.version(name).unwrap_or_default();
            let text = files.map_err(anyhow::Error::from).and_then(|files| {
                let text = files.into_iter().map(|(path, bytes)| {
                    String::from_utf8(bytes)
                        .map(|text| (path.clone(), text))
                        .with_context(|| format!("{path} is not text"))
                });
                text.collect::<Result<Files>>()
            });
            match text.and_then(|files| parse(&files)) {
                Ok(parsed) => return Ok(parsed),
                Err(e) => {
                    log::warn!("pack {name} version {version} failed to load: {e:#}");
                    self.errors
                        .insert(name.to_owned(), format!("version {version} failed: {e:#}"));
                    if !self.installed.roll_back(name)? {
                        bail!("pack {name} cannot be rolled back");
                    }
                }
            }
        }
    }

    /// The version of `name` installed, if it is newer than the seed copy built in; otherwise the
    /// seed copy is the one in use (a newer Renegade may carry a newer one).
    fn newer_than_seed(&self, name: &str) -> Option<u64> {
        let installed = self.installed.version(name);
        installed.filter(|&version| version > seed_version(name))
    }

    /// Asks the source for every pack's manifest, if updates are on and the last check was six
    /// hours ago or more. Called at start and as pages load: a browser nobody uses needs no
    /// fresh packs.
    pub fn check_if_old(&mut self, engine: &impl Engine) {
        if !self.on || self.checked.is_some_and(|at| at.elapsed() < CHECK_EVERY) {
            return;
        }
        self.checked = Some(Instant::now());
        for (name, _, _) in SEEDS {
            let source = match (self.source.as_deref(), &self.keys) {
                (Some(source), keys) if !keys.is_empty() => source.to_owned(),
                _ => continue,
            };
            if self.pending.contains_key(*name) {
                continue;
            }
            let mut fetch = Fetch::default();
            for file in ["manifest.json", "manifest.json.sig"] {
                let id = engine.fetch(&format!("{source}{name}/{file}"));
                self.fetching
                    .insert(id, ((*name).to_owned(), file.to_owned()));
                fetch.waiting += 1;
            }
            self.pending.insert((*name).to_owned(), fetch);
        }
    }

    /// Whether fetch `id` is the channel's.
    pub fn owns(&self, id: u64) -> bool {
        self.fetching.contains_key(&id)
    }

    /// A fetch of the channel's ended. Once a pack's manifest and signature are in and check
    /// out, the files that changed are fetched (those the version in use, or the seed copy,
    /// already has are not); once those are in, the version is installed. The name of a pack
    /// installed now, for its subsystem to load it.
    pub fn fetched(
        &mut self,
        engine: &impl Engine,
        id: u64,
        result: Result<Vec<u8>, String>,
    ) -> Option<String> {
        let (name, path) = self.fetching.remove(&id)?;
        let fetch = self.pending.get_mut(&name)?;
        match result {
            Ok(body) => {
                fetch.got.insert(path, body);
                fetch.waiting -= 1;
            }
            Err(e) => return self.fail(&name, format!("{path}: {e}")),
        }
        if fetch.waiting > 0 {
            return None;
        }
        let Some(manifest) = fetch.manifest.clone() else {
            return self.checked_manifest(engine, &name);
        };
        let fetch = self.pending.remove(&name)?;
        let raw = &fetch.got["manifest.json"];
        let signature = &fetch.got["manifest.json.sig"];
        match self
            .installed
            .install(&manifest, raw, signature, &fetch.got)
        {
            Ok(()) => {
                log::info!("pack {name} version {} installed", manifest.version);
                self.errors.remove(&name);
                Some(name)
            }
            Err(e) => self.fail(&name, e.to_string()),
        }
    }

    /// The manifest and signature of `name` are in: checked, and what it needs fetched.
    fn checked_manifest(&mut self, engine: &impl Engine, name: &str) -> Option<String> {
        let fetch = self.pending.get(name)?;
        let checked = verify(
            name,
            &fetch.got["manifest.json"],
            &fetch.got["manifest.json.sig"],
            &self.keys,
            env!("CARGO_PKG_VERSION"),
        );
        let manifest = match checked {
            Ok(manifest) => manifest,
            Err(e) => return self.fail(name, e.to_string()),
        };
        let in_use = self.newer_than_seed(name).unwrap_or(seed_version(name));
        if manifest.version <= in_use || self.installed.is_bad(name, manifest.version) {
            self.pending.remove(name);
            self.errors.remove(name);
            return None;
        }
        let installed = self
            .newer_than_seed(name)
            .and_then(|_| self.installed.files(name));
        let current: BTreeMap<String, Vec<u8>> = match installed {
            Some(files) => files.unwrap_or_default(),
            None => seed(name)
                .unwrap_or_default()
                .into_iter()
                .map(|(p, t)| (p, t.into_bytes()))
                .collect(),
        };
        let source = self.source.clone().unwrap_or_default();
        let fetch = self.pending.get_mut(name)?;
        for file in &manifest.files {
            match current.get(&file.path) {
                Some(bytes) if hash(bytes) == file.hash => {
                    fetch.got.insert(file.path.clone(), bytes.clone());
                }
                _ => {
                    let id = engine.fetch(&format!("{source}{name}/{}", file.path));
                    self.fetching
                        .insert(id, (name.to_owned(), file.path.clone()));
                    fetch.waiting += 1;
                }
            }
        }
        fetch.manifest = Some(manifest);
        if fetch.waiting > 0 {
            return None;
        }
        // Every file the same as now: installed at once (a new version that only renamed or
        // dropped files).
        let fetch = self.pending.remove(name)?;
        let manifest = fetch.manifest.as_ref()?;
        let raw = &fetch.got["manifest.json"];
        let signature = &fetch.got["manifest.json.sig"];
        match self.installed.install(manifest, raw, signature, &fetch.got) {
            Ok(()) => {
                log::info!("pack {name} version {} installed", manifest.version);
                self.errors.remove(name);
                Some(name.to_owned())
            }
            Err(e) => self.fail(name, e.to_string()),
        }
    }

    fn fail(&mut self, name: &str, why: String) -> Option<String> {
        log::warn!("pack {name} not updated: {why}");
        self.pending.remove(name);
        // Its other fetches still under way are forgotten: they must not land in a later check.
        self.fetching.retain(|_, (pack, _)| pack != name);
        self.errors.insert(name.to_owned(), why);
        None
    }

    /// Switches updates on or off (Settings › Shield).
    pub fn set_on(&mut self, store: &Writer, engine: &impl Engine, on: bool) {
        self.on = on;
        store.set(UPDATES, &on);
        if on {
            self.checked = None;
            self.check_if_old(engine);
        }
    }

    /// For the settings page: whether updates are on and have a source, and each pack's version
    /// in use (none: the one built in) and its last error.
    pub fn json(&self) -> Value {
        let packs: Vec<Value> = SEEDS
            .iter()
            .map(|(name, seed, _)| {
                json!({
                    "name": name,
                    "version": self.newer_than_seed(name),
                    "seed": seed,
                    "error": self.errors.get(*name),
                })
            })
            .collect();
        json!({ "on": self.on, "source": self.source.is_some(), "packs": packs })
    }
}

/// The `shield-core` pack, read and checked.
pub struct ShieldCore {
    stand_ins: Vec<renegade_shield::Resource>,
    /// Its `stand-ins.json`, for the verifier's script stand-ins (taken at start).
    pub stand_ins_json: String,
    integrity: String,
    heuristics: Value,
    params: String,
    sponsored: String,
    sponsorblock: renegade_shield::sponsorblock::Pack,
    unwraps: Vec<Unwrap>,
    walls: Value,
    owners: renegade_shield::reinsert::Owners,
    /// Taken at start: the lists compile with them.
    pub wall_loaders: String,
    /// Taken at start: the site fixes are checked against them.
    pub limits: Limits,
}

impl ShieldCore {
    pub fn parse(files: &Files) -> Result<Self> {
        let stand_ins_json = file(files, "stand-ins.json")?.to_owned();
        // Checked here too, so a pack whose script stand-ins fail is rolled back.
        renegade_shield::verifier::script_stand_ins(&stand_ins_json)?;
        Ok(Self {
            stand_ins: renegade_shield::stand_ins(&stand_ins_json)?,
            stand_ins_json,
            integrity: file(files, "integrity.txt")?.to_owned(),
            heuristics: renegade_shield::agent::heuristics(file(files, "heuristics.json")?)?,
            params: file(files, "params.txt")?.to_owned(),
            sponsored: file(files, "sponsored.txt")?.to_owned(),
            sponsorblock: renegade_shield::sponsorblock::pack(file(files, "sponsorblock.json")?)?,
            unwraps: renegade_shield::unwraps(file(files, "unwrap.json")?)?,
            walls: renegade_shield::verifier::walls(file(files, "walls.json")?)?,
            owners: renegade_shield::reinsert::owners(file(files, "owners.json")?)?,
            wall_loaders: file(files, "wall-loaders.txt")?.to_owned(),
            limits: Limits::from_json(file(files, "recipe-limits.json")?)?,
        })
    }

    /// Gives Shield what it takes while running: the stand-ins, the integrity allowlist, the
    /// heuristics, tracking parameters and redirect trackers, sponsored rules, SponsorBlock's
    /// endpoint and categories, wall phrases, and the sites' owners.
    pub fn apply(&self, shield: &Shield) {
        shield.set_stand_ins(self.stand_ins.clone());
        shield.set_integrity(&self.integrity);
        shield.set_heuristics(self.heuristics.clone());
        shield.set_params(&self.params);
        shield.set_sponsored(&self.sponsored);
        shield.set_sponsorblock(self.sponsorblock.clone());
        shield.set_unwraps(self.unwraps.clone());
        shield.set_walls(self.walls.clone());
        shield.set_owners(self.owners.clone());
    }
}

/// The `sites` pack's recipes (each `.json` file one), each checked against `limits` and a
/// pack's: one refused fails the pack.
pub fn sites(files: &Files, limits: &Limits) -> Result<Vec<String>> {
    let recipes = files.iter().filter(|(path, _)| path.ends_with(".json"));
    recipes
        .map(|(path, text)| {
            let recipe = validate(text, limits).with_context(|| path.clone())?;
            if recipe.origin != Origin::Pack {
                bail!("{path} is not a pack's recipe");
            }
            Ok(text.clone())
        })
        .collect()
}

/// A CRLSet: its sequence number and its bytes, as Chromium reads them.
pub struct CrlSet {
    sequence: u32,
    bytes: Vec<u8>,
}

/// The `crlset` pack (D150): its `crl-set.b64`, decoded and checked to be a CRLSet. Its header is
/// a little-endian `u16` length, then JSON (Chromium's `net/cert/crl_set.cc`).
pub fn crl_set(files: &Files) -> Result<CrlSet> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(file(files, "crl-set.b64")?.trim())
        .context("crl-set.b64 is not base64")?;
    let length = match bytes.get(..2) {
        Some(&[low, high]) => usize::from(u16::from_le_bytes([low, high])),
        _ => bail!("the CRLSet has no header"),
    };
    let header = bytes
        .get(2..2 + length)
        .context("the CRLSet's header is cut short")?;
    let header: Value = serde_json::from_slice(header).context("the CRLSet's header")?;
    if header["ContentType"] != "CRLSet" || header["Version"] != 0 {
        bail!("not a CRLSet");
    }
    let sequence = header["Sequence"]
        .as_u64()
        .and_then(|s| u32::try_from(s).ok());
    let sequence = sequence.context("the CRLSet has no sequence number")?;
    Ok(CrlSet { sequence, bytes })
}

/// Puts `crl` where Chromium's CRLSet component finds it as it registers at start (S10):
/// `<engine dir>/CertificateRevocation/<sequence>/`, the file `crl-set` and a component manifest.
/// Chromium takes the highest version there, deletes the others, and takes a CRLSet only if its
/// sequence is newer than the one it has. Nothing is written when both files are there already.
pub fn install_crl_set(engine_dir: &std::path::Path, crl: &CrlSet) -> Result<()> {
    let dir = engine_dir
        .join("CertificateRevocation")
        .join(crl.sequence.to_string());
    let path = dir.join("crl-set");
    let manifest_path = dir.join("manifest.json");
    if manifest_path.exists() && std::fs::read(&path).is_ok_and(|on_disk| on_disk == crl.bytes) {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    std::fs::write(&path, &crl.bytes)?;
    // The manifest last: a folder without one is not a version Chromium takes, so a write cut
    // short is never loaded.
    let manifest =
        json!({ "manifest_version": 2, "name": "crl-set", "version": crl.sequence.to_string() });
    std::fs::write(manifest_path, manifest.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use renegade_engine::FakeEngine;

    #[test]
    fn the_crlset_is_checked_and_put_where_chromium_reads_it() {
        use base64::Engine as _;
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let pack = |text: String| Files::from([("crl-set.b64".to_owned(), text)]);
        // The seed copy is Google's CRLSet.
        let seed = crl_set(&seed("crlset").unwrap()).unwrap();
        assert!(seed.sequence > 0);
        // A header alone is a CRLSet; anything else is refused.
        let header = br#"{"Version":0,"ContentType":"CRLSet","Sequence":7,"BlockedSPKIs":[]}"#;
        let mut bytes = (header.len() as u16).to_le_bytes().to_vec();
        bytes.extend_from_slice(header);
        let crl = crl_set(&pack(encode(&bytes))).unwrap();
        assert_eq!(crl.sequence, 7);
        assert!(crl_set(&pack(encode(&bytes[..10]))).is_err());
        assert!(crl_set(&pack(encode(b"\x02\x00{}"))).is_err());
        assert!(crl_set(&pack("not base64!".to_owned())).is_err());
        assert!(crl_set(&Files::new()).is_err());

        let engine = dir("crlset");
        install_crl_set(&engine, &crl).unwrap();
        let version = engine.join("CertificateRevocation").join("7");
        assert_eq!(std::fs::read(version.join("crl-set")).unwrap(), bytes);
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(version.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["version"], "7");
        // Again: nothing to write. A file missing is written again.
        let written = std::fs::metadata(version.join("crl-set"))
            .unwrap()
            .modified()
            .unwrap();
        install_crl_set(&engine, &crl).unwrap();
        let again = std::fs::metadata(version.join("crl-set"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(written, again);
        std::fs::remove_file(version.join("manifest.json")).unwrap();
        install_crl_set(&engine, &crl).unwrap();
        assert!(version.join("manifest.json").exists());
        let _ = std::fs::remove_dir_all(&engine);
    }
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    fn signer() -> Ed25519KeyPair {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
    }

    /// A signed version of `name` with `files`: the manifest, its signature.
    fn signed(key: &Ed25519KeyPair, name: &str, version: u64, files: &Files) -> (Vec<u8>, Vec<u8>) {
        let list: Vec<Value> = files
            .iter()
            .map(|(path, text)| json!({ "path": path, "size": text.len(), "hash": hash(text.as_bytes()) }))
            .collect();
        let raw = json!({ "name": name, "version": version, "files": list }).to_string();
        let signature = key.sign(raw.as_bytes()).as_ref().to_vec();
        (raw.into_bytes(), signature)
    }

    fn dir(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("renegade-packs-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Answers the channel's fetches from `served` (path under the source → body) until none is
    /// left; the packs installed.
    fn serve(
        packs: &mut Packs,
        fake: &FakeEngine,
        served: &HashMap<String, Vec<u8>>,
    ) -> Vec<String> {
        let mut installed = Vec::new();
        loop {
            let calls = fake.take_calls();
            let fetches: Vec<(u64, String)> = calls
                .into_iter()
                .filter_map(|call| match call {
                    renegade_engine::Call::Fetch { id, url } => Some((id, url)),
                    _ => None,
                })
                .collect();
            if fetches.is_empty() {
                return installed;
            }
            for (id, url) in fetches {
                // The packs repository's by path.
                let path = url.strip_prefix("http://packs.test/").unwrap_or(&url);
                let body = served.get(path).cloned().ok_or_else(|| "404".to_owned());
                installed.extend(packs.fetched(fake, id, body));
            }
        }
    }

    #[test]
    fn every_seed_pack_loads() {
        let mut packs = Packs::open(dir("seeds"), None, true).unwrap();
        let core = packs.load("shield-core", ShieldCore::parse).unwrap();
        // SponsorBlock travels with shield-core: applied, Shield has its pack.
        let lists =
            crate::shield::ShieldLists::open(dir("seeds-lists"), Vec::new(), None, Vec::new(), "");
        let watch = "https://www.youtube.com/watch?v=rnGdTest001";
        assert!(lists.shield.sponsorblock(watch).is_none());
        core.apply(&lists.shield);
        assert!(lists.shield.sponsorblock(watch).is_some());
        let sites = packs.load("sites", |f| sites(f, &core.limits)).unwrap();
        assert!(!sites.is_empty());
        packs
            .load("lists", |f| {
                Ok(renegade_shield::index(file(f, "lists.json")?)?)
            })
            .unwrap();
        packs
            .load("destinations", |f| {
                Ok(renegade_nav::Patterns::from_pack(file(
                    f,
                    "destinations.json",
                )?)?)
            })
            .unwrap();
        packs
            .load("nudges", |f| {
                crate::nudges::from_pack(file(f, "nudges.json")?)
            })
            .unwrap();
        packs
            .load("translate", |f| {
                crate::translate::from_pack(file(f, "translate.json")?)?;
                crate::bergamot::from_pack(
                    file(f, "models.json")?,
                    file(f, "bergamot-translator.js")?,
                )
            })
            .unwrap();
        packs
            .load("search", |f| {
                crate::address::SearchEngines::from_pack(file(f, "engines.json")?)
            })
            .unwrap();
        packs
            .load("consent", |f| {
                renegade_shield::consent::library(
                    file(f, "autoconsent.js")?,
                    file(f, "rules.json")?,
                )?;
                Ok(renegade_shield::consent::tables(
                    file(f, "rules.json")?,
                    file(f, "consent.json")?,
                )?)
            })
            .unwrap();
        assert_eq!(packs.json()["packs"][0]["version"], Value::Null);
    }

    #[test]
    fn a_version_installed_that_is_not_newer_than_the_seed_is_not_used() {
        // As a newer Renegade finds it: what an older one installed is its own seed's version.
        let key = signer();
        let public: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
        let root = dir("older");
        let mut packs = Packs::with_keys(root.clone(), vec![public], None, true);
        let mut files = seed("sites").unwrap();
        files.insert("example.json".into(), "{}".into());
        let (raw, sig) = signed(&key, "sites", seed_version("sites"), &files);
        let manifest = verify("sites", &raw, &sig, &[public], "0.1.0").unwrap();
        let bytes = files
            .iter()
            .map(|(p, t)| (p.clone(), t.as_bytes().to_vec()))
            .collect();
        packs
            .installed
            .install(&manifest, &raw, &sig, &bytes)
            .unwrap();
        assert_eq!(packs.load("sites", |f| Ok(f.len())).unwrap(), 1);
        let listed = packs.json();
        let sites = listed["packs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "sites")
            .unwrap();
        assert_eq!(
            (&sites["version"], &sites["seed"]),
            (&Value::Null, &json!(seed_version("sites")))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_signed_version_is_fetched_installed_and_a_broken_one_rolled_back() {
        let key = signer();
        let public: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
        let root = dir("channel");
        let mut packs = Packs::with_keys(
            root.clone(),
            vec![public],
            Some("http://packs.test/".into()),
            true,
        );
        let fake = FakeEngine::new();
        let base = seed_version("sites");
        // The seed's own version, or an older one, played back: refused, nothing more fetched,
        // and the seed copy stays in use.
        let mut files = seed("sites").unwrap();
        let mut served = HashMap::new();
        for old in [base, base - 1] {
            let (raw, sig) = signed(&key, "sites", old, &files);
            served.insert("sites/manifest.json".to_owned(), raw);
            served.insert("sites/manifest.json.sig".to_owned(), sig);
            packs.checked = None;
            packs.check_if_old(&fake);
            assert!(serve(&mut packs, &fake, &served).is_empty());
            assert_eq!(packs.installed.version("sites"), None);
        }
        // The next version of `sites`: youtube.json as built in, and a second recipe.
        let extra = r#"{"id":"pack:example.com:1","site":"example.com","origin":"pack","version":1,"created":"2026-11-24","filters":["example.com##.ad"]}"#;
        files.insert("example.json".into(), extra.into());
        let (raw, sig) = signed(&key, "sites", base + 1, &files);
        served.insert("sites/manifest.json".to_owned(), raw);
        served.insert("sites/manifest.json.sig".to_owned(), sig);
        served.insert("sites/example.json".to_owned(), extra.as_bytes().to_vec());
        packs.checked = None;
        packs.check_if_old(&fake);
        let installed = serve(&mut packs, &fake, &served);
        assert_eq!(installed, ["sites"]);
        // Only what changed was fetched; the other packs had nothing served.
        assert!(
            packs.json()["packs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "lists" && p["error"].is_string())
        );
        let limits =
            Limits::from_json(&seed("shield-core").unwrap()["recipe-limits.json"]).unwrap();
        let loaded = packs.load("sites", |f| sites(f, &limits)).unwrap();
        assert_eq!(loaded.len(), 2);
        // Within six hours, no second check.
        packs.check_if_old(&fake);
        assert!(fake.take_calls().is_empty());
        // The version after it breaks a recipe: installed (it is signed), refused when loaded,
        // rolled back, and not installed again.
        packs.checked = None;
        let mut broken = files.clone();
        broken.insert(
            "example.json".into(),
            extra.replace("example.com##.ad", "##.ad"),
        );
        let (raw, sig) = signed(&key, "sites", base + 2, &broken);
        served.insert("sites/manifest.json".to_owned(), raw);
        served.insert("sites/manifest.json.sig".to_owned(), sig);
        served.insert(
            "sites/example.json".to_owned(),
            broken["example.json"].as_bytes().to_vec(),
        );
        packs.check_if_old(&fake);
        assert_eq!(serve(&mut packs, &fake, &served), ["sites"]);
        let loaded = packs.load("sites", |f| sites(f, &limits)).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(packs.installed.version("sites"), Some(base + 1));
        packs.checked = None;
        packs.check_if_old(&fake);
        assert!(serve(&mut packs, &fake, &served).is_empty());
        // A signature by another key: refused, nothing installed.
        packs.checked = None;
        let (raw, _) = signed(&key, "sites", base + 3, &files);
        let (_, other) = signed(&signer(), "sites", base + 3, &files);
        served.insert("sites/manifest.json".to_owned(), raw);
        served.insert("sites/manifest.json.sig".to_owned(), other);
        packs.check_if_old(&fake);
        assert!(serve(&mut packs, &fake, &served).is_empty());
        assert_eq!(packs.installed.version("sites"), Some(base + 1));
        let error = packs.json()["packs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "sites")
            .unwrap()["error"]
            .clone();
        assert!(error.as_str().unwrap().contains("signature"), "{error}");
        // Off: nothing asked.
        packs.on = false;
        packs.checked = None;
        packs.check_if_old(&fake);
        assert!(fake.take_calls().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
