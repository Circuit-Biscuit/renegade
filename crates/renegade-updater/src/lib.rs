//! The updater (docs/specs/updater.md). M2 builds its pack half: a pack's signed manifest checked
//! against the keys compiled into the app, and its versions installed in the profile, switched
//! and rolled back. It fetches nothing itself: the app downloads through the engine's network
//! (D22) and hands the bytes over. M8 adds the app update: [`release`].
#![forbid(unsafe_code)]

pub mod authenticode;
pub mod install;
pub mod patch;
pub mod release;

use ring::{digest, signature};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the signature does not match the key")]
    Signature,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn invalid(why: impl Into<String>) -> Error {
    Error::Invalid(why.into())
}

/// A manifest may be this long.
const MANIFEST_MAX: usize = 64 << 10;
/// A pack's file may be this long (the consent pack's rules are half a megabyte).
pub const FILE_MAX: u64 = 32 << 20;
const FILES_MAX: usize = 100;

/// A pack's manifest, `manifest.json`: its files with their sizes and hashes. Signed, beside it,
/// by `manifest.json.sig`: a detached Ed25519 signature over its exact bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    /// Grows with every signed change.
    pub version: u64,
    pub files: Vec<File>,
    /// The oldest Renegade that can read this version (`x.y.z`), if it needs a newer one than
    /// the pack's earlier versions did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_app: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub path: String,
    pub size: u64,
    /// `sha256:<64 hex digits>`.
    pub hash: String,
}

/// The Ed25519 key in a public key PEM, as `openssl pkey -pubout` writes it.
pub fn public_key(pem: &str) -> Result<[u8; 32], Error> {
    use base64::Engine as _;
    // SubjectPublicKeyInfo for Ed25519: this prefix, then the 32 bytes of the key.
    const PREFIX: [u8; 12] = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body.trim())
        .map_err(|_| invalid("not a PEM key"))?;
    der.strip_prefix(&PREFIX)
        .and_then(|key| key.try_into().ok())
        .ok_or_else(|| invalid("not an Ed25519 public key"))
}

/// `sha256:<hex>` of `bytes`, as manifests name files.
pub fn hash(bytes: &[u8]) -> String {
    named(digest::digest(&digest::SHA256, bytes))
}

/// [`hash`] of the file at `path`, read a megabyte at a time (the engine's DLL is hundreds).
pub fn hash_file(path: &Path) -> io::Result<String> {
    use io::Read as _;
    let mut file = fs::File::open(path)?;
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(named(context.finish())),
            n => context.update(&buffer[..n]),
        }
    }
}

fn named(digest: digest::Digest) -> String {
    let hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// Whether `signature` is one of `keys`' Ed25519 signatures over `bytes`.
fn signed(bytes: &[u8], signature: &[u8], keys: &[[u8; 32]]) -> bool {
    keys.iter().any(|key| {
        signature::UnparsedPublicKey::new(&signature::ED25519, key)
            .verify(bytes, signature)
            .is_ok()
    })
}

/// A pack's name, or a file's in it: lower-case letters, digits, `.`, `_` and `-`, not starting
/// or ending with a dot. No folders: nothing a manifest says can reach outside its pack's
/// directory. Not a Windows device name (`con`, `nul`, `com1`…, with any extension), and no
/// trailing dot, which Windows drops (`a.` would be `a`). The data is signed; this is a second
/// line.
fn is_name(name: &str) -> bool {
    is_part(name, 64) && !name.bytes().any(|b| b.is_ascii_uppercase())
}

/// [`is_name`], upper-case letters allowed (the engine's files have them: `locales/en-US.pak`),
/// `max` bytes long at most. Device names in any case, as Windows reads them.
fn is_part(name: &str, max: usize) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit());
    !name.is_empty()
        && name.len() <= max
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !device
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn is_hash(hash: &str) -> bool {
    hash.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    })
}

/// `x.y.z` as numbers; anything after a `-` or `+` is left out.
fn version_of(text: &str) -> Option<(u64, u64, u64)> {
    let core = text.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The manifest of pack `name`, if `signature` is one of `keys`' over its exact bytes, it says
/// only what a manifest may, and Renegade `app` (its version) can read it.
pub fn verify(
    name: &str,
    manifest: &[u8],
    signature: &[u8],
    keys: &[[u8; 32]],
    app: &str,
) -> Result<Manifest, Error> {
    if manifest.len() > MANIFEST_MAX {
        return Err(invalid("the manifest is longer than 64 KB"));
    }
    if !signed(manifest, signature, keys) {
        return Err(Error::Signature);
    }
    let parsed: Manifest =
        serde_json::from_slice(manifest).map_err(|e| invalid(format!("the manifest: {e}")))?;
    if parsed.name != name || !is_name(name) {
        return Err(invalid(format!("the manifest is not pack {name}'s")));
    }
    if parsed.files.is_empty() || parsed.files.len() > FILES_MAX {
        return Err(invalid("a pack has 1 to 100 files"));
    }
    let mut paths: Vec<&str> = parsed.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.len() != parsed.files.len() {
        return Err(invalid("a file is named twice"));
    }
    for file in &parsed.files {
        if !is_name(&file.path) || file.path == "manifest.json" || file.path.ends_with(".sig") {
            return Err(invalid(format!(
                "`{}` is not a pack file's name",
                file.path
            )));
        }
        if file.size > FILE_MAX || !is_hash(&file.hash) {
            return Err(invalid(format!("`{}`: its size or hash", file.path)));
        }
    }
    if let Some(min) = &parsed.min_app {
        let (Some(min), Some(app)) = (version_of(min), version_of(app)) else {
            return Err(invalid("min_app is not a version"));
        };
        if app < min {
            return Err(invalid("the pack needs a newer Renegade"));
        }
    }
    Ok(parsed)
}

/// The packs installed in a profile (`profile/packs/`). `<name>/<version>/` holds a version:
/// its files, `manifest.json` and `manifest.json.sig`. `<name>/current.json` names the version
/// in use and the one before it; none means the seed copy the app carries. A version that
/// failed to load leaves `<name>/<version>.bad`, so it is not installed again.
pub struct Installed {
    dir: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Current {
    version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<u64>,
}

impl Installed {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn pack(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn current(&self, name: &str) -> Option<Current> {
        let text = fs::read(self.pack(name).join("current.json")).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// The version of `name` in use; none: the seed copy.
    pub fn version(&self, name: &str) -> Option<u64> {
        self.current(name).map(|c| c.version)
    }

    /// Whether `version` of `name` failed to load here before.
    pub fn is_bad(&self, name: &str, version: u64) -> bool {
        self.pack(name).join(format!("{version}.bad")).exists()
    }

    /// The files of the version of `name` in use, by name (none: the seed copy is in use). A
    /// file its manifest lists that cannot be read is an error, for the caller to roll back.
    pub fn files(&self, name: &str) -> Option<Result<BTreeMap<String, Vec<u8>>, Error>> {
        let version = self.version(name)?;
        let dir = self.pack(name).join(version.to_string());
        let read = || -> Result<_, Error> {
            let manifest: Manifest = serde_json::from_slice(&fs::read(dir.join("manifest.json"))?)
                .map_err(|e| invalid(e.to_string()))?;
            let mut files = BTreeMap::new();
            for file in manifest.files {
                let bytes = fs::read(dir.join(&file.path))?;
                files.insert(file.path, bytes);
            }
            Ok(files)
        };
        Some(read())
    }

    /// Installs `manifest` (verified; `raw` and `signature` are kept beside it) with `files`,
    /// every file it lists by name, and makes it the version in use, the one before it kept for a
    /// roll back. Each file's size and hash is checked before anything is written; a version
    /// that failed before is refused.
    pub fn install(
        &self,
        manifest: &Manifest,
        raw: &[u8],
        signature: &[u8],
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), Error> {
        let name = &manifest.name;
        if self.is_bad(name, manifest.version) {
            return Err(invalid(format!(
                "version {} failed before",
                manifest.version
            )));
        }
        for file in &manifest.files {
            let bytes = files
                .get(&file.path)
                .ok_or_else(|| invalid(format!("`{}` is missing", file.path)))?;
            if bytes.len() as u64 != file.size || hash(bytes) != file.hash {
                return Err(invalid(format!("`{}` is not the file signed", file.path)));
            }
        }
        let pack = self.pack(name);
        let part = pack.join(format!("{}.part", manifest.version));
        let done = pack.join(manifest.version.to_string());
        let _ = fs::remove_dir_all(&part);
        fs::create_dir_all(&part)?;
        for file in &manifest.files {
            fs::write(part.join(&file.path), &files[&file.path])?;
        }
        fs::write(part.join("manifest.json"), raw)?;
        fs::write(part.join("manifest.json.sig"), signature)?;
        let _ = fs::remove_dir_all(&done);
        fs::rename(&part, &done)?;
        let previous = self.version(name).filter(|&v| v != manifest.version);
        self.point(
            name,
            Some(Current {
                version: manifest.version,
                previous,
            }),
        )?;
        // Only the version in use and the one before it are kept.
        let keep = [Some(manifest.version), previous];
        for entry in fs::read_dir(&pack)?.flatten() {
            let file_name = entry.file_name();
            let old = file_name.to_str().and_then(|n| n.parse::<u64>().ok());
            if old.is_some_and(|v| !keep.contains(&Some(v))) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(())
    }

    /// Rolls `name` back from the version in use, which failed to load: it is marked bad and
    /// removed, and the version before it is used, or the seed copy if there is none. False if
    /// the seed copy was in use already.
    pub fn roll_back(&self, name: &str) -> Result<bool, Error> {
        let Some(current) = self.current(name) else {
            return Ok(false);
        };
        let pack = self.pack(name);
        fs::write(pack.join(format!("{}.bad", current.version)), b"")?;
        let back = current.previous.map(|version| Current {
            version,
            previous: None,
        });
        self.point(name, back)?;
        let _ = fs::remove_dir_all(pack.join(current.version.to_string()));
        Ok(true)
    }

    /// Writes the pointer to the version in use, or removes it (the seed copy): replaced whole,
    /// through a temporary file, so a crash leaves the old pointer or the new one.
    fn point(&self, name: &str, current: Option<Current>) -> Result<(), Error> {
        let path = self.pack(name).join("current.json");
        let Some(current) = current else {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        };
        let temporary = path.with_extension("json.tmp");
        let text = serde_json::to_vec(&current).map_err(|e| invalid(e.to_string()))?;
        fs::write(&temporary, text)?;
        fs::rename(&temporary, &path)?;
        Ok(())
    }

    /// Where the packs are.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    struct Signer(Ed25519KeyPair);

    impl Signer {
        fn new() -> Self {
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
            Self(Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap())
        }

        fn key(&self) -> [u8; 32] {
            self.0.public_key().as_ref().try_into().unwrap()
        }

        /// A signed manifest of `name` at `version` for `files`.
        fn pack(&self, name: &str, version: u64, files: &[(&str, &str)]) -> (Vec<u8>, Vec<u8>) {
            let manifest = Manifest {
                name: name.into(),
                version,
                files: files
                    .iter()
                    .map(|(path, text)| File {
                        path: (*path).into(),
                        size: text.len() as u64,
                        hash: hash(text.as_bytes()),
                    })
                    .collect(),
                min_app: None,
            };
            self.sign(serde_json::to_vec(&manifest).unwrap())
        }

        fn sign(&self, raw: Vec<u8>) -> (Vec<u8>, Vec<u8>) {
            let signature = self.0.sign(&raw).as_ref().to_vec();
            (raw, signature)
        }
    }

    fn files(list: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
        list.iter()
            .map(|(p, t)| ((*p).to_owned(), t.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn names_stay_in_their_folder_and_are_no_windows_device() {
        for good in [
            "youtube.json",
            "stand-ins.json",
            "a_b.txt",
            "console.json",
            "com.json",
            "lpt10",
        ] {
            assert!(is_name(good), "{good}");
        }
        for bad in [
            "",
            ".hidden",
            "a.",
            "a..",
            "../x",
            "a/b",
            "a\\b",
            "A.json",
            "a b",
            "con",
            "con.json",
            "nul.txt",
            "prn",
            "aux.json",
            "com1",
            "com9.json",
            "lpt1",
            "lpt3.txt",
        ] {
            assert!(!is_name(bad), "{bad}");
        }
        assert!(!is_name(&"a".repeat(65)));
    }

    #[test]
    fn the_pack_key_is_read_from_its_pem() {
        let pem = include_str!("../../../packaging/signing/pack-signing.pub.pem");
        assert!(public_key(pem).is_ok());
        assert!(public_key("-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----").is_err());
        assert_eq!(
            hash(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn only_a_manifest_signed_by_the_key_that_says_what_it_may_is_taken() {
        let signer = Signer::new();
        let keys = [signer.key()];
        let (raw, sig) = signer.pack("sites", 3, &[("youtube.json", "{}")]);
        let manifest = verify("sites", &raw, &sig, &keys, "0.1.0").unwrap();
        assert_eq!((manifest.version, manifest.files.len()), (3, 1));
        // Another key, a changed byte, another pack's name.
        let other = Signer::new();
        assert!(matches!(
            verify("sites", &raw, &sig, &[other.key()], "0.1.0"),
            Err(Error::Signature)
        ));
        let mut changed = raw.clone();
        changed[10] ^= 1;
        assert!(matches!(
            verify("sites", &changed, &sig, &keys, "0.1.0"),
            Err(Error::Signature)
        ));
        assert!(verify("lists", &raw, &sig, &keys, "0.1.0").is_err());
        // Signed, but saying what a manifest may not.
        for bad in [
            r#"{"name":"sites","version":1,"files":[{"path":"../x.json","size":1,"hash":"sha256:00"}]}"#,
            r#"{"name":"sites","version":1,"files":[{"path":"a/b.json","size":2,"hash":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}]}"#,
            r#"{"name":"sites","version":1,"files":[]}"#,
            r#"{"name":"sites","version":1,"files":[{"path":"a.json","size":1,"hash":"md5:00"}]}"#,
            r#"{"name":"sites","version":1,"files":[{"path":"manifest.json","size":1,"hash":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}]}"#,
            r#"{"name":"sites","version":1,"files":[{"path":"a.json","size":1,"hash":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}],"script":"x"}"#,
        ] {
            let (raw, sig) = signer.sign(bad.as_bytes().to_vec());
            assert!(
                verify("sites", &raw, &sig, &keys, "0.1.0").is_err(),
                "{bad}"
            );
        }
        // A version this Renegade is too old for.
        let newer = r#"{"name":"sites","version":1,"files":[{"path":"a.json","size":1,"hash":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}],"min_app":"0.2.0"}"#;
        let (raw, sig) = signer.sign(newer.as_bytes().to_vec());
        assert!(verify("sites", &raw, &sig, &keys, "0.1.9").is_err());
        assert!(verify("sites", &raw, &sig, &keys, "0.2.0").is_ok());
    }

    #[test]
    fn versions_are_installed_switched_and_rolled_back() {
        let dir =
            std::env::temp_dir().join(format!("renegade-updater-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let installed = Installed::new(dir.clone());
        let signer = Signer::new();
        let keys = [signer.key()];
        assert_eq!(installed.version("sites"), None);
        assert!(installed.files("sites").is_none());
        let install = |version: u64, list: &[(&str, &str)]| {
            let (raw, sig) = signer.pack("sites", version, list);
            let manifest = verify("sites", &raw, &sig, &keys, "0.1.0").unwrap();
            installed.install(&manifest, &raw, &sig, &files(list))
        };
        install(1, &[("a.json", "one")]).unwrap();
        install(2, &[("a.json", "two")]).unwrap();
        // A file that is not the one signed: nothing written, version 2 still in use.
        let (raw, sig) = signer.pack("sites", 3, &[("a.json", "three")]);
        let manifest = verify("sites", &raw, &sig, &keys, "0.1.0").unwrap();
        assert!(
            installed
                .install(&manifest, &raw, &sig, &files(&[("a.json", "evil!")]))
                .is_err()
        );
        assert!(!dir.join("sites/3").exists());
        assert_eq!(installed.version("sites"), Some(2));
        install(3, &[("a.json", "three")]).unwrap();
        // Two versions kept: the one in use and the one before.
        assert!(!dir.join("sites/1").exists());
        let text = |installed: &Installed| {
            installed
                .files("sites")
                .map(|f| f.unwrap()["a.json"].clone())
        };
        assert_eq!(text(&installed), Some(b"three".to_vec()));
        // Version 3 fails to load: back to 2, and 3 is never installed again; then the seed.
        assert!(installed.roll_back("sites").unwrap());
        assert_eq!(text(&installed), Some(b"two".to_vec()));
        assert!(installed.is_bad("sites", 3));
        assert!(install(3, &[("a.json", "three")]).is_err());
        assert!(installed.roll_back("sites").unwrap());
        assert_eq!(installed.version("sites"), None);
        assert!(!installed.roll_back("sites").unwrap());
        install(4, &[("a.json", "four")]).unwrap();
        assert_eq!(text(&installed), Some(b"four".to_vec()));
        let _ = fs::remove_dir_all(&dir);
    }
}
