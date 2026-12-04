//! The on-device translator's files (docs/specs/translate.md, D177): Bergamot, Firefox's
//! translation engine, and its models, as the `translate` pack lists them (`models.json`, from
//! Mozilla's Remote Settings). A language pair's files are downloaded the first time a page needs
//! them, from Mozilla's servers (ARCHITECTURE §12), checked against the pack's hashes, unpacked
//! (zstd) on a thread of their own and kept in `<profile>/translate`. The shell's translator
//! worker (`ui/translate-worker.js`) reads them from `renegade://shell/translate/`.

use anyhow::{Result, bail};
use renegade_engine::{Engine, Waker};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The largest file the pack may name, packed or not: the biggest models are some 40 MB.
const FILE_MAX: u64 = 200 << 20;
/// The kinds of a model's files, as the worker names them.
const KINDS: [&str; 5] = ["model", "lex", "vocab", "srcvocab", "trgvocab"];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct File {
    pub name: String,
    pub url: String,
    /// The zstd file's size and hash (`sha256:…`), as downloaded.
    pub size: u64,
    pub hash: String,
    /// The file's, unpacked.
    pub unpacked_size: u64,
    pub unpacked_hash: String,
}

impl File {
    /// Its name on disk and in the worker's addresses: the unpacked hash's start before the
    /// name, so a newer model of the same name is a file of its own.
    pub fn stored(&self) -> String {
        let hash = self.unpacked_hash.trim_start_matches("sha256:");
        format!("{}-{}", &hash[..12.min(hash.len())], self.name)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub from: String,
    pub to: String,
    #[allow(dead_code)]
    pub version: String,
    pub files: BTreeMap<String, File>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Engined {
    version: String,
    release: String,
    firefox: String,
    wasm: File,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    #[allow(dead_code)]
    about: String,
    #[allow(dead_code)]
    checked: String,
    engine: Engined,
    pairs: Vec<Pair>,
}

/// What the pack offers: the engine, its glue and the pairs.
pub struct Catalog {
    pub wasm: File,
    /// `bergamot-translator.js`: Mozilla's glue for this wasm.
    pub glue: String,
    pub pairs: Vec<Pair>,
}

/// The pack's `models.json` and glue, read and checked: files only over `https`, names that are
/// file names, sizes within reason, each pair with a model and its vocabulary.
pub fn from_pack(models: &str, glue: &str) -> Result<Catalog> {
    let pack: Pack = serde_json::from_str(models)?;
    let _ = (
        &pack.engine.version,
        &pack.engine.release,
        &pack.engine.firefox,
    );
    let check = |f: &File| -> Result<()> {
        let name_ok = !f.name.is_empty()
            && f.name.len() <= 100
            && !f.name.starts_with('.')
            && (f.name.bytes()).all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        let hashed = |h: &str| {
            h.strip_prefix("sha256:")
                .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        if !name_ok
            || !f.url.starts_with("https://")
            || !hashed(&f.hash)
            || !hashed(&f.unpacked_hash)
        {
            bail!(
                "{}: not a file name, an https address and two SHA-256 hashes",
                f.name
            );
        }
        if f.size > FILE_MAX || f.unpacked_size > FILE_MAX {
            bail!("{}: too big", f.name);
        }
        Ok(())
    };
    check(&pack.engine.wasm)?;
    let mut seen = HashSet::new();
    for p in &pack.pairs {
        let code =
            |c: &str| (2..=3).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase());
        if !code(&p.from) || !code(&p.to) || p.from == p.to || !seen.insert((&p.from, &p.to)) {
            bail!("pair {}-{}: not two languages of its own", p.from, p.to);
        }
        let vocab = p.files.contains_key("vocab")
            || (p.files.contains_key("srcvocab") && p.files.contains_key("trgvocab"));
        if !p.files.contains_key("model") || !vocab {
            bail!("pair {}-{}: no model or vocabulary", p.from, p.to);
        }
        for (kind, f) in &p.files {
            if !KINDS.contains(&kind.as_str()) {
                bail!("pair {}-{}: unknown file kind {kind}", p.from, p.to);
            }
            check(f)?;
        }
    }
    if !glue.contains("function loadBergamot") {
        bail!("bergamot-translator.js is not the engine's glue");
    }
    Ok(Catalog {
        wasm: pack.engine.wasm,
        glue: glue.to_owned(),
        pairs: pack.pairs,
    })
}

impl Catalog {
    /// The pairs that translate `from` into `to`: one, or two through English.
    pub fn route(&self, from: &str, to: &str) -> Option<Vec<&Pair>> {
        let pair = |a: &str, b: &str| self.pairs.iter().find(|p| p.from == a && p.to == b);
        if from == to {
            return None;
        }
        if let Some(direct) = pair(from, to) {
            return Some(vec![direct]);
        }
        Some(vec![pair(from, "en")?, pair("en", to)?])
    }

    /// Every file of the route: the engine's and the pairs'.
    pub fn files<'a>(&'a self, route: &[&'a Pair]) -> Vec<&'a File> {
        let pairs = route.iter().flat_map(|p| p.files.values());
        std::iter::once(&self.wasm).chain(pairs).collect()
    }

    fn named(&self, stored: &str) -> Option<&File> {
        let pairs = self.pairs.iter().flat_map(|p| p.files.values());
        std::iter::once(&self.wasm)
            .chain(pairs)
            .find(|f| f.stored() == stored)
    }
}

/// What a download came to, once unpacked.
type Unpacked = Arc<Mutex<Vec<(String, Result<(), String>)>>>;

/// The files on this computer, and those on their way.
pub struct Store {
    folder: PathBuf,
    /// Downloads under way: the engine's fetch id, and the file.
    fetching: HashMap<u64, File>,
    /// Bytes received of each file downloading, by its stored name.
    pub received: HashMap<String, u64>,
    /// Files downloading or unpacking, by stored name.
    busy: HashSet<String>,
    unpacked: Unpacked,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            fetching: HashMap::new(),
            received: HashMap::new(),
            busy: HashSet::new(),
            unpacked: Arc::default(),
        }
    }

    fn path(&self, file: &File) -> PathBuf {
        self.folder.join(file.stored())
    }

    /// Whether `file` is here, whole. ponytail: its size, not its hash, is checked again (it
    /// was hashed when it came); a hash per start when a damaged model shows up.
    pub fn ready(&self, file: &File) -> bool {
        std::fs::metadata(self.path(file)).is_ok_and(|m| m.len() == file.unpacked_size)
    }

    pub fn busy(&self, file: &File) -> bool {
        self.busy.contains(&file.stored())
    }

    /// Downloads `file` unless it is here or on its way.
    pub fn fetch(&mut self, file: &File, engine: &dyn Engine) {
        if self.ready(file) || self.busy(file) {
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&self.folder) {
            log::warn!("the translator's folder cannot be made: {e}");
            return;
        }
        let packed = self.path(file).with_extension("zst");
        let id = engine.fetch_to_file(&file.url, &packed);
        self.busy.insert(file.stored());
        self.fetching.insert(id, file.clone());
    }

    /// A download's progress, if it is one of these.
    pub fn progress(&mut self, id: u64, received: u64) -> bool {
        let Some(file) = self.fetching.get(&id) else {
            return false;
        };
        self.received.insert(file.stored(), received);
        true
    }

    /// A download ended, if it is one of these: checked and unpacked on a thread of its own,
    /// which wakes the app when done ([`Store::woken`]).
    pub fn fetched(&mut self, id: u64, result: Result<u64, String>, waker: Waker) -> bool {
        let Some(file) = self.fetching.remove(&id) else {
            return false;
        };
        let (path, unpacked) = (self.path(&file), Arc::clone(&self.unpacked));
        std::thread::spawn(move || {
            let packed = path.with_extension("zst");
            let done = result.and_then(|_| unpack(&file, &packed, &path));
            let _ = std::fs::remove_file(&packed);
            if let Err(e) = &done {
                log::warn!("translator file {}: {e}", file.name);
            }
            if let Ok(mut list) = unpacked.lock() {
                list.push((file.stored(), done));
            }
            waker();
        });
        true
    }

    /// The files unpacked (or failed) since last asked, by stored name.
    pub fn woken(&mut self) -> Vec<(String, Result<(), String>)> {
        let done = self
            .unpacked
            .lock()
            .map(|mut l| std::mem::take(&mut *l))
            .unwrap_or_default();
        for (name, _) in &done {
            self.busy.remove(name);
            self.received.remove(name);
        }
        done
    }

    /// A file the worker asks for (`renegade://shell/translate/<stored name>`): only one the
    /// pack names, and only once it is here.
    pub fn read(&self, catalog: &Catalog, stored: &str) -> Option<Vec<u8>> {
        let file = catalog.named(stored)?;
        self.ready(file)
            .then(|| std::fs::read(self.path(file)).ok())?
    }

    /// The bytes the files here take.
    pub fn size(&self) -> u64 {
        std::fs::read_dir(&self.folder)
            .map(|dir| {
                dir.flatten()
                    .filter_map(|e| e.metadata().ok())
                    .map(|m| m.len())
                    .sum()
            })
            .unwrap_or(0)
    }

    /// Deletes every file here, but those on their way.
    pub fn delete(&self) {
        for entry in std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let busy = self.busy.iter().any(|b| name.starts_with(b.as_str()));
            if !busy {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Checks the downloaded `packed` file against `file`'s hash, unpacks it (at most its unpacked
/// size) and checks that, then puts it at `path`.
fn unpack(file: &File, packed: &Path, path: &Path) -> Result<(), String> {
    let got = renegade_updater::hash_file(packed).map_err(|e| e.to_string())?;
    if got != file.hash {
        return Err(format!(
            "its download is not the one the pack names ({got})"
        ));
    }
    let input = std::fs::File::open(packed).map_err(|e| e.to_string())?;
    let mut decoder = ruzstd::decoding::StreamingDecoder::new(std::io::BufReader::new(input))
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::with_capacity(usize::try_from(file.unpacked_size).unwrap_or(0));
    (&mut decoder)
        .take(file.unpacked_size + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let hash = renegade_updater::hash(&bytes);
    if bytes.len() as u64 != file.unpacked_size || hash != file.unpacked_hash {
        return Err("unpacked, it is not the file the pack names".into());
    }
    let part = path.with_extension("part");
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    out.write_all(&bytes).map_err(|e| e.to_string())?;
    drop(out);
    std::fs::rename(&part, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODELS: &str = include_str!("../../../packs/translate/models.json");
    const GLUE: &str = include_str!("../../../packs/translate/bergamot-translator.js");

    #[test]
    fn the_pack_is_read_and_pairs_route_through_english() {
        let catalog = from_pack(MODELS, GLUE).unwrap();
        let route = |a, b| {
            (catalog.route(a, b).unwrap_or_default().iter())
                .map(|p| format!("{}-{}", p.from, p.to))
                .collect::<Vec<_>>()
        };
        assert_eq!(route("de", "en"), ["de-en"]);
        assert_eq!(route("en", "fr"), ["en-fr"]);
        assert_eq!(route("de", "fr"), ["de-en", "en-fr"]);
        assert!(route("en", "en").is_empty());
        assert!(route("xx", "en").is_empty());
        let files = catalog.files(&catalog.route("de", "fr").unwrap());
        assert_eq!(files[0], &catalog.wasm);
        assert!(files.len() >= 5);
    }

    #[test]
    fn a_pack_that_names_odd_files_is_refused() {
        let good: serde_json::Value = serde_json::from_str(MODELS).unwrap();
        let refused = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut pack = good.clone();
            change(&mut pack);
            from_pack(&pack.to_string(), GLUE).is_err()
        };
        assert!(!refused(&|_| {}));
        assert!(refused(
            &|p| p["engine"]["wasm"]["url"] = "http://x.example/w".into()
        ));
        assert!(refused(&|p| p["engine"]["wasm"]["name"] = "../evil".into()));
        assert!(refused(&|p| p["engine"]["wasm"]["hash"] = "md5:1".into()));
        assert!(refused(
            &|p| p["engine"]["wasm"]["unpackedSize"] = (FILE_MAX + 1).into()
        ));
        assert!(refused(
            &|p| p["pairs"][0]["files"]["evil"] = p["pairs"][0]["files"]["model"].clone()
        ));
        assert!(refused(&|p| {
            p["pairs"][0]["files"]
                .as_object_mut()
                .unwrap()
                .remove("model");
        }));
        assert!(refused(&|p| p["pairs"][1] = p["pairs"][0].clone()));
        assert!(from_pack(MODELS, "alert(1)").is_err());
    }

    #[test]
    fn a_download_is_unpacked_only_if_it_is_the_file_the_pack_names() {
        let dir = std::env::temp_dir().join(format!("renegade-bergamot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let frame = ruzstd::encoding::compress_to_vec(
            &b"hello\n"[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let frame = frame.as_slice();
        let packed = dir.join("f.zst");
        let file = |hash: String| File {
            name: "f".into(),
            url: "https://x.example/f".into(),
            size: frame.len() as u64,
            hash,
            unpacked_size: 6,
            unpacked_hash: renegade_updater::hash(b"hello\n"),
        };
        let path = dir.join("f");
        std::fs::write(&packed, frame).unwrap();
        assert!(unpack(&file("sha256:00".into()), &packed, &path).is_err());
        assert!(!path.exists());
        let right = file(renegade_updater::hash(frame));
        unpack(&right, &packed, &path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hello\n");
        // Unpacked, it must be the file the pack names too.
        let mut wrong = right.clone();
        wrong.unpacked_hash = renegade_updater::hash(b"other\n");
        assert!(unpack(&wrong, &packed, &dir.join("g")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
