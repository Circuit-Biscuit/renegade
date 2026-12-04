//! The app update (docs/specs/updater.md, M8): a release's signed manifest, checked against the
//! update keys compiled into the app, and the plan that turns the version installed into it. A
//! file is linked when the version installed has it, patched when the release carries a patch
//! from a file installed, and fetched whole otherwise; when that adds up to most of the
//! installer, the installer is fetched instead. Like the packs, the manifest names files by
//! SHA-256 (D70).

use crate::{Error, hash_file, invalid, is_hash, is_part, signed, version_of};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::Path,
};

/// A release manifest may be this long (the engine's 60-odd files with three patches each take
/// some 40 KB).
const MANIFEST_MAX: usize = 1 << 20;
const FILES_MAX: usize = 5000;
/// Any file, download or installer may be this long (the engine's DLL is a few hundred MB).
const SIZE_MAX: u64 = 2 << 30;
/// The only manifest format there is. A change older clients cannot read gets a new number,
/// and they then take the installer.
const SCHEMA: u32 = 1;
/// The patch formats this updater applies; a patch in another is left out, and the file is
/// fetched whole.
const ALGOS: [&str; 1] = ["zstd-ref"];

/// A release's manifest, `manifest.json` at the update source, signed by `manifest.json.sig`
/// beside it: a detached Ed25519 signature over its exact bytes. Unknown fields are ignored,
/// so a later release can add one without cutting older clients off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub schema: u32,
    pub product: String,
    pub channel: String,
    pub platform: String,
    /// `x.y.z`.
    pub version: String,
    pub released: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_url: Option<String>,
    /// The oldest launcher that can start this version; an older one takes the installer.
    pub min_launcher: u32,
    /// Every file of the version's directory.
    pub files: Vec<File>,
    pub installer: Download,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct File {
    /// Relative to the version's directory, `/` between folders.
    pub path: String,
    pub size: u64,
    /// `sha256:<64 hex digits>`.
    pub hash: String,
    /// The file, zstd-compressed.
    pub full: Download,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<Patch>,
}

/// Something to fetch: `url` is relative to the manifest's, so a release is fetched from the
/// source the user set, whatever the manifest says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Download {
    pub url: String,
    pub size: u64,
    pub hash: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    /// The hash of the file it applies to, whatever version or path it is at.
    pub from: String,
    pub algo: String,
    pub url: String,
    pub size: u64,
    pub hash: String,
}

/// What the update source must say, and what is installed.
pub struct Expect<'a> {
    pub platform: &'a str,
    pub channel: &'a str,
    /// The version running.
    pub version: &'a str,
}

/// `raw`, the manifest of a release newer than `expect.version`, if `signature` is one of
/// `keys`' over its exact bytes and it says only what a manifest may. `None`: no newer release.
pub fn check(
    raw: &[u8],
    signature: &[u8],
    keys: &[[u8; 32]],
    expect: &Expect,
) -> Result<Option<Release>, Error> {
    if raw.len() > MANIFEST_MAX {
        return Err(invalid("the release manifest is longer than 1 MB"));
    }
    if !signed(raw, signature, keys) {
        return Err(Error::Signature);
    }
    let release: Release =
        serde_json::from_slice(raw).map_err(|e| invalid(format!("the release manifest: {e}")))?;
    if release.schema != SCHEMA || release.product != "renegade" {
        return Err(invalid("not a release manifest this updater reads"));
    }
    if release.platform != expect.platform || release.channel != expect.channel {
        return Err(invalid(format!(
            "a release for {} {}",
            release.platform, release.channel
        )));
    }
    let (Some(new), Some(old)) = (version_of(&release.version), version_of(expect.version)) else {
        return Err(invalid("the release's version is not x.y.z"));
    };
    if release.files.is_empty() || release.files.len() > FILES_MAX {
        return Err(invalid("a release has 1 to 5000 files"));
    }
    let mut paths = BTreeSet::new();
    for file in &release.files {
        // Windows' names ignore case: `A.dll` and `a.dll` are one file.
        if !is_path(&file.path) || !paths.insert(file.path.to_ascii_lowercase()) {
            return Err(invalid(format!(
                "`{}` is not a release file's path",
                file.path
            )));
        }
        let patches = file.patches.iter().map(|p| (&p.url, p.size, &p.hash));
        let ok = file.size <= SIZE_MAX
            && is_hash(&file.hash)
            && file.patches.iter().all(|p| is_hash(&p.from))
            && [(&file.full.url, file.full.size, &file.full.hash)]
                .into_iter()
                .chain(patches)
                .all(is_download);
        if !ok {
            return Err(invalid(format!("`{}`: a size, hash or url", file.path)));
        }
    }
    let installer = &release.installer;
    if !is_download((&installer.url, installer.size, &installer.hash)) {
        return Err(invalid("the installer's size, hash or url"));
    }
    Ok((new > old).then_some(release))
}

fn is_download((url, size, hash): (&String, u64, &String)) -> bool {
    is_path(url) && size <= SIZE_MAX && is_hash(hash)
}

/// A relative path of plain names, `/` between them: nothing a manifest says can reach outside
/// the version's directory, or away from the update source.
fn is_path(path: &str) -> bool {
    path.len() <= 255 && path.split('/').all(|part| is_part(part, 128))
}

/// What every flat name of a file in a folder of the update tree starts with ([`asset_name`]).
const UPDATE_PREFIX: &str = "update__";

/// The manifest's name, and with `.sig` its signature's, among Renegade's own GitHub release
/// assets: after `renegade-…` in GitHub's list, as the files are (D169). A server of folders
/// (`--tree=yes`, a fork's source) keeps `manifest.json`.
pub const FLAT_MANIFEST: &str = "update-manifest.json";

/// The name `url` (a path of the update tree, such as `files/<hash>.zst`) has as a GitHub
/// release asset, which has no folders (D169). GitHub keeps letters, digits, `.`, `-` and `_`
/// and rewrites the rest, a leading or trailing `.` too, so: `/` becomes `__`, any other byte
/// but a letter, digit, `-` or an inner `.` becomes `_` and two lowercase hex digits, and the
/// rest stays. Every `_` starts one of those two, so no two paths share a name. A path in a
/// folder also starts with `update__`, so that GitHub, which lists a release's assets by name,
/// shows the installer and the portable zip (`renegade-…`) before the updater's files; a name
/// without a `/` cannot start so, since its `_` are escaped. A name with no `/` and nothing to
/// escape, such as the installer's, stays as it is.
pub fn asset_name(url: &str) -> String {
    let last = url.len().saturating_sub(1);
    let mut name = String::with_capacity(url.len() + 8);
    if url.contains('/') {
        name.push_str(UPDATE_PREFIX);
    }
    for (i, byte) in url.bytes().enumerate() {
        match byte {
            b'/' => name.push_str("__"),
            b'.' if i != 0 && i != last => name.push('.'),
            b if b.is_ascii_alphanumeric() || b == b'-' => name.push(b as char),
            b => name.push_str(&format!("_{b:02x}")),
        }
    }
    name
}

/// How the version installed becomes the release.
#[derive(Debug, PartialEq)]
pub struct Plan {
    /// One per file of the release, in its order. Empty when the installer is taken.
    pub steps: Vec<Step>,
    /// The bytes to fetch.
    pub download: u64,
    /// Fetch the installer instead: the launcher is too old for the release, or the files to
    /// fetch add up to most of the installer.
    pub installer: bool,
}

#[derive(Debug, PartialEq)]
pub struct Step {
    /// The release file's path.
    pub path: String,
    pub how: How,
}

#[derive(Debug, PartialEq)]
pub enum How {
    /// The version installed has the file, at this path.
    Link(String),
    /// This patch makes it from the file installed at this path.
    Patch(String, Patch),
    /// Fetched whole.
    Full,
}

/// The plan from the version installed in `installed` to `release`, for launcher `launcher`.
/// Every file installed is hashed, so it runs off the UI thread. A file unreadable is planned
/// as fetched.
pub fn plan(release: &Release, installed: &Path, launcher: u32) -> Plan {
    let installer = Plan {
        steps: Vec::new(),
        download: release.installer.size,
        installer: true,
    };
    if launcher < release.min_launcher {
        return installer;
    }
    let mut have = HashMap::new();
    for path in files(installed, "") {
        if let Ok(hash) = hash_file(&installed.join(&path)) {
            have.entry(hash).or_insert(path);
        }
    }
    let mut download = 0;
    let steps = release
        .files
        .iter()
        .map(|file| {
            let how = if let Some(path) = have.get(&file.hash) {
                How::Link(path.clone())
            } else if let Some((path, patch)) = file
                .patches
                .iter()
                .filter(|p| ALGOS.contains(&p.algo.as_str()))
                .filter_map(|p| Some((have.get(&p.from)?, p)))
                .min_by_key(|(_, p)| p.size)
            {
                download += patch.size;
                How::Patch(path.clone(), patch.clone())
            } else {
                download += file.full.size;
                How::Full
            };
            Step {
                path: file.path.clone(),
                how,
            }
        })
        .collect();
    // ponytail: three quarters, a guess; the measured patch sizes (M8's last task) may move it.
    if download.saturating_mul(4) >= release.installer.size.saturating_mul(3) {
        return installer;
    }
    Plan {
        steps,
        download,
        installer: false,
    }
}

/// The files under `dir`, as `/`-separated paths below `prefix` (`""` for all), in no order.
pub fn files(dir: &Path, prefix: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(|n| format!("{prefix}{n}")) else {
            continue;
        };
        match entry.file_type() {
            Ok(t) if t.is_dir() => found.extend(files(&entry.path(), &format!("{name}/"))),
            Ok(t) if t.is_file() => found.push(name),
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash;
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    fn key_pair() -> Ed25519KeyPair {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
    }

    fn download(name: &str, size: u64) -> Download {
        Download {
            url: format!("files/{name}"),
            size,
            hash: hash(name.as_bytes()),
        }
    }

    /// A release of `files` (path, contents, patches), the installer `installer` bytes long.
    fn release(files: &[(&str, &str, Vec<Patch>)], installer: u64) -> Release {
        Release {
            schema: 1,
            product: "renegade".into(),
            channel: "stable".into(),
            platform: "windows-x64".into(),
            version: "0.2.0".into(),
            released: "2026-12-01T10:00:00Z".into(),
            notes_url: None,
            min_launcher: 1,
            files: files
                .iter()
                .map(|(path, text, patches)| File {
                    path: (*path).into(),
                    size: text.len() as u64,
                    hash: hash(text.as_bytes()),
                    full: download(path, 100),
                    patches: patches.clone(),
                })
                .collect(),
            installer: download("setup.exe", installer),
        }
    }

    fn patch(from: &str, algo: &str, size: u64) -> Patch {
        Patch {
            from: hash(from.as_bytes()),
            algo: algo.into(),
            url: format!("patches/{size}"),
            size,
            hash: hash(b"patch"),
        }
    }

    const EXPECT: Expect = Expect {
        platform: "windows-x64",
        channel: "stable",
        version: "0.1.0",
    };

    #[test]
    fn only_a_newer_release_signed_by_the_key_that_says_what_it_may_is_taken() {
        let pair = key_pair();
        let keys = [<[u8; 32]>::try_from(pair.public_key().as_ref()).unwrap()];
        let sign = |r: &Release| {
            let raw = serde_json::to_vec(r).unwrap();
            let sig = pair.sign(&raw).as_ref().to_vec();
            (raw, sig)
        };
        let good = release(&[("renegade.dll", "app", vec![])], 1000);
        let (raw, sig) = sign(&good);
        assert_eq!(
            check(&raw, &sig, &keys, &EXPECT).unwrap(),
            Some(good.clone())
        );
        // Another key, a changed byte.
        let other = key_pair();
        let other = [<[u8; 32]>::try_from(other.public_key().as_ref()).unwrap()];
        assert!(matches!(
            check(&raw, &sig, &other, &EXPECT),
            Err(Error::Signature)
        ));
        let mut changed = raw.clone();
        changed[20] ^= 1;
        assert!(matches!(
            check(&changed, &sig, &keys, &EXPECT),
            Err(Error::Signature)
        ));
        // Not newer: nothing to do.
        for version in ["0.2.0", "0.3.1"] {
            let expect = Expect { version, ..EXPECT };
            assert_eq!(check(&raw, &sig, &keys, &expect).unwrap(), None);
        }
        // A field this updater does not know is fine.
        let mut value = serde_json::to_value(&good).unwrap();
        value["delta_index"] = "later".into();
        let raw = serde_json::to_vec(&value).unwrap();
        let sig = pair.sign(&raw).as_ref().to_vec();
        assert!(check(&raw, &sig, &keys, &EXPECT).unwrap().is_some());
        // Signed, but not for this updater, or saying what a manifest may not.
        let bad: [fn(&mut Release); 12] = [
            |r| r.platform = "linux-x64".into(),
            |r| r.channel = "beta".into(),
            |r| r.schema = 2,
            |r| r.version = "next".into(),
            |r| r.files.clear(),
            |r| r.files[0].path = "../renegade.dll".into(),
            |r| r.files[0].path = "C:/renegade.dll".into(),
            |r| r.files[0].path = "a\\b.dll".into(),
            |r| r.files[0].path = "locales/NUL.pak".into(),
            |r| r.files[0].full.url = "https://elsewhere.example/x".into(),
            |r| r.installer.hash = "md5:00".into(),
            |r| {
                r.files.push(File {
                    path: "Renegade.DLL".into(),
                    ..r.files[0].clone()
                })
            },
        ];
        for (i, change) in bad.iter().enumerate() {
            let mut release = good.clone();
            change(&mut release);
            let (raw, sig) = sign(&release);
            assert!(check(&raw, &sig, &keys, &EXPECT).is_err(), "change {i}");
        }
    }

    /// [`asset_name`] backwards: what proves no two paths share a name.
    fn path_of(name: &str) -> String {
        let name = name.strip_prefix(UPDATE_PREFIX).unwrap_or(name);
        let (mut bytes, mut rest) = (Vec::new(), name.as_bytes());
        while let [first, tail @ ..] = rest {
            rest = match (first, tail) {
                (b'_', [b'_', tail @ ..]) => {
                    bytes.push(b'/');
                    tail
                }
                (b'_', [a, b, tail @ ..]) => {
                    let hex = std::str::from_utf8(&[*a, *b]).unwrap().to_owned();
                    bytes.push(u8::from_str_radix(&hex, 16).unwrap());
                    tail
                }
                (byte, tail) => {
                    bytes.push(*byte);
                    tail
                }
            };
        }
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn a_tree_path_becomes_one_asset_name_github_keeps_and_back() {
        assert_eq!(
            asset_name("files/versions/0.1.0/libcef.dll"),
            "update__files__versions__0.1.0__libcef.dll"
        );
        // GitHub lists assets by name, without case: the downloads come first.
        let mut listed = [
            asset_name("patches/aa-bb.zst"),
            format!("{FLAT_MANIFEST}.sig"),
            asset_name("files/0123.zst"),
            FLAT_MANIFEST.to_owned(),
            asset_name("renegade-0.2.0-windows-x64-setup.exe"),
            asset_name("renegade-0.2.0-windows-x64-portable.zip"),
        ];
        listed.sort_by_key(|name| name.to_lowercase());
        assert!(listed[0].starts_with("renegade-") && listed[1].starts_with("renegade-"));
        assert_eq!(
            asset_name("renegade-0.2.0-windows-x64-setup.exe"),
            "renegade-0.2.0-windows-x64-setup.exe"
        );
        assert_eq!(asset_name("my file.v2.zst"), "my_20file.v2.zst");
        assert_eq!(asset_name(".a."), "_2ea_2e");
        let paths = [
            "files/0123abcd.zst",
            "patches/aa-bb.zst",
            "a_b/c",
            "a/_b/c",
            "a__b",
            "update__x",
            "update/x",
            "a//b",
            "x_2f",
            "x/",
            "dots. and spaces .txt",
            "ünï/cödé",
            "",
        ];
        let mut names = BTreeSet::new();
        for path in paths {
            let name = asset_name(path);
            assert!(
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                    && !name.starts_with('.')
                    && !name.ends_with('.'),
                "{name}"
            );
            assert_eq!(path_of(&name), path);
            assert!(names.insert(name), "{path}");
        }
    }

    #[test]
    fn files_installed_are_linked_patched_or_fetched_and_a_big_plan_takes_the_installer() {
        let dir =
            std::env::temp_dir().join(format!("renegade-release-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("locales")).unwrap();
        for (path, text) in [
            ("same.dll", "same"),
            ("locales/old.pak", "old"),
            ("app.dll", "app 1"),
        ] {
            fs::write(dir.join(path), text).unwrap();
        }
        let files = [
            // Unchanged, though it moved.
            ("locales/same.dll", "same", vec![]),
            // The smaller patch from a file installed; not the one from a file that is not.
            (
                "app.dll",
                "app 2",
                vec![
                    patch("app 1", "zstd-ref", 30),
                    patch("app 0", "zstd-ref", 5),
                    patch("app 1", "zstd-ref", 20),
                ],
            ),
            // Only a patch in a format this updater does not know: fetched whole.
            ("locales/old.pak", "new", vec![patch("old", "bsdiff-9", 1)]),
            ("new.bin", "new file", vec![]),
        ];
        let plan = super::plan(&release(&files, 1000), &dir, 1);
        let how: Vec<_> = plan
            .steps
            .iter()
            .map(|s| (s.path.as_str(), &s.how))
            .collect();
        assert_eq!(
            how,
            [
                ("locales/same.dll", &How::Link("same.dll".into())),
                (
                    "app.dll",
                    &How::Patch("app.dll".into(), patch("app 1", "zstd-ref", 20))
                ),
                ("locales/old.pak", &How::Full),
                ("new.bin", &How::Full),
            ]
        );
        assert_eq!((plan.download, plan.installer), (220, false));
        // The same files against a smaller installer, or a launcher too old: the installer.
        for (installer, launcher) in [(293, 1), (1000, 0)] {
            let plan = super::plan(&release(&files, installer), &dir, launcher);
            assert_eq!(
                (plan.steps.len(), plan.download, plan.installer),
                (0, installer, true)
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
