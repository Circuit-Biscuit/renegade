//! The release tool (docs/specs/updater.md, "Release pipeline"): turns a build into what the
//! update source serves.
//!
//! ```text
//! cargo run --release -p renegade-updater --bin release -- --build=<dir> --version=x.y.z
//!     --released=<RFC 3339 time> --installer=<file> --key=<private key PEM> --out=<dir>
//!     [--previous=<dir>]… [--channel=stable] [--platform=windows-x64] [--notes-url=<URL>]
//!     [--public-key=<public key PEM>] [--signer=<certificate> | --unsigned=yes] [--tree=yes]
//! ```
//!
//! `--build` is the new version's complete directory, `--previous` up to three earlier ones (the
//! newest first). `--out` gets `files/<hash>.zst` for every file, `patches/<from>-<to>.zst` from
//! each earlier version's file at the same path that differs (kept only when smaller than the
//! full file), the installer, `manifest.json` and `manifest.json.sig`, signed with `--key` (an
//! Ed25519 key, as `scripts/new-signing-keys.ps1` writes it) and checked against the update key
//! compiled into the app (`--public-key` names another: a fork's, or a test's). The installer
//! must be Authenticode-signed with the key of the certificate the app pins (`--signer` names
//! another; `--unsigned=yes` skips it for a development build).
//! Names are content hashes, so the output of several releases can share one folder. A table of
//! sizes goes to the standard output.
//!
//! `--out` is flat by default: each path of the tree under the name [`release::asset_name`]
//! gives it (`files/<hash>.zst` as `files__<hash>.zst`), so every file uploads as an asset of
//! the tag's GitHub release, which has no folders (D169). `manifest.json`, its signature and
//! the installer keep their names. `--tree=yes` writes the folders instead, for a server of
//! one's own (a fork's, or a local one for a check).

use renegade_updater::{
    authenticode, hash_file,
    patch::{compress, create},
    public_key,
    release::{self, Download, Expect, File, Patch, Release},
};
use ring::signature::Ed25519KeyPair;
use std::{
    collections::HashMap,
    error::Error,
    fs,
    io::BufWriter,
    path::{Path, PathBuf},
    process::ExitCode,
};

/// The key the app checks manifests with: a release signed with another is refused here first.
const UPDATE_KEY: &str = include_str!("../../../../packaging/signing/update-signing.pub.pem");
/// The certificate whose key must have signed the installer (D130), which the updater runs when
/// patches would cost more.
const SIGNER: &[u8] = include_bytes!("../../../../packaging/signing/renegade-selfsigned.cer");
const PREVIOUS_MAX: usize = 3;

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("release: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let mut named: HashMap<&str, Vec<&str>> = HashMap::new();
    for arg in &args {
        let (name, value) = arg
            .strip_prefix("--")
            .and_then(|a| a.split_once('='))
            .ok_or_else(|| format!("`{arg}`: arguments are --name=value"))?;
        named.entry(name).or_default().push(value);
    }
    let one = |name: &str, default: Option<&'static str>| -> Result<String, Box<dyn Error>> {
        match named.get(name).map(Vec::as_slice) {
            Some([value]) => Ok((*value).to_owned()),
            None => default
                .map(str::to_owned)
                .ok_or_else(|| format!("--{name} is needed").into()),
            Some(_) => Err(format!("--{name} is given twice").into()),
        }
    };
    let build = PathBuf::from(one("build", None)?);
    let out = PathBuf::from(one("out", None)?);
    let previous: Vec<PathBuf> = named
        .get("previous")
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .collect();
    if previous.len() > PREVIOUS_MAX {
        return Err("patches come from three earlier versions at most".into());
    }
    let key = key(&fs::read_to_string(one("key", None)?)?)?;
    // What the updater will check, checked first (`--unsigned=yes` for a development build).
    let installer = PathBuf::from(one("installer", None)?);
    if named.get("unsigned").map(Vec::as_slice) != Some(&["yes"]) {
        let signer = match named.get("signer") {
            Some(_) => fs::read(one("signer", None)?)?,
            None => SIGNER.to_vec(),
        };
        authenticode::verify(&fs::read(&installer)?, &signer)
            .map_err(|e| format!("the installer: {e}"))?;
    }

    let tree = named.get("tree").map(Vec::as_slice) == Some(&["yes"]);
    if tree {
        fs::create_dir_all(out.join("files"))?;
        fs::create_dir_all(out.join("patches"))?;
    } else {
        fs::create_dir_all(&out)?;
    }
    let out = Out { dir: out, tree };
    let mut paths = release::files(&build, "");
    paths.sort();
    let mut files = Vec::new();
    println!(
        "{:<48} {:>12} {:>12} {:>12}",
        "file", "size", "full", "patch"
    );
    for path in paths {
        let file = file(&build, &previous, &path, &out)?;
        let patch = file.patches.iter().map(|p| p.size).min();
        println!(
            "{path:<48} {:>12} {:>12} {:>12}",
            file.size,
            file.full.size,
            patch.map_or("-".to_owned(), |p| p.to_string())
        );
        files.push(file);
    }
    let installer_name = installer
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the installer's name")?
        .to_owned();
    fs::copy(&installer, out.path(&installer_name))?;
    let release = Release {
        schema: 1,
        product: "renegade".into(),
        channel: one("channel", Some("stable"))?,
        platform: one("platform", Some("windows-x64"))?,
        version: one("version", None)?,
        released: one("released", None)?,
        notes_url: named
            .get("notes-url")
            .and_then(|v| v.first())
            .map(|v| (*v).to_owned()),
        min_launcher: renegade_updater::install::LAUNCHER,
        files,
        installer: Download {
            url: installer_name,
            size: fs::metadata(&installer)?.len(),
            hash: hash_file(&installer)?,
        },
    };
    let raw = serde_json::to_vec_pretty(&release)?;
    let signature = key.sign(&raw);
    // What the app will do with it: the signature, the paths, the sizes.
    let expect = Expect {
        platform: &release.platform,
        channel: &release.channel,
        version: "0.0.0",
    };
    let public = match named.get("public-key") {
        Some(_) => fs::read_to_string(one("public-key", None)?)?,
        None => UPDATE_KEY.to_owned(),
    };
    release::check(&raw, signature.as_ref(), &[public_key(&public)?], &expect)?
        .ok_or("the version is not x.y.z above 0.0.0")?;
    let manifest = match out.tree {
        true => "manifest.json",
        false => release::FLAT_MANIFEST,
    };
    fs::write(out.dir.join(manifest), &raw)?;
    fs::write(out.dir.join(format!("{manifest}.sig")), signature.as_ref())?;
    let full: u64 = release.files.iter().map(|f| f.full.size).sum();
    println!(
        "{} files, {full} bytes compressed, installer {} bytes",
        release.files.len(),
        release.installer.size
    );
    Ok(())
}

/// The private key in a PEM `PRIVATE KEY` (PKCS #8, as `openssl genpkey -algorithm ed25519`
/// writes it).
fn key(pem: &str) -> Result<Ed25519KeyPair, Box<dyn Error>> {
    use base64::Engine as _;
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(body.trim())?;
    Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der)
        .map_err(|_| "--key is not an Ed25519 private key".into())
}

/// Where the release goes, and how.
struct Out {
    dir: PathBuf,
    /// Folders, not GitHub's flat asset names.
    tree: bool,
}

impl Out {
    /// Where the file the manifest names `url` goes.
    fn path(&self, url: &str) -> PathBuf {
        match self.tree {
            true => self.dir.join(url),
            false => self.dir.join(release::asset_name(url)),
        }
    }
}

/// The manifest entry of `path` in `build`, its full file and its patches written to `out`.
fn file(build: &Path, previous: &[PathBuf], path: &str, out: &Out) -> Result<File, Box<dyn Error>> {
    let source = build.join(path);
    let new = fs::read(&source)?;
    let hash = renegade_updater::hash(&new);
    let hex = &hash["sha256:".len()..];
    let size = new.len() as u64;
    let url = format!("files/{hex}.zst");
    let full = written(out, &url, |w| compress(&new[..], size, w))?;
    let mut patches: Vec<Patch> = Vec::new();
    for dir in previous {
        let Ok(old) = fs::read(dir.join(path)) else {
            continue;
        };
        let from = renegade_updater::hash(&old);
        if from == hash || patches.iter().any(|p| p.from == from) {
            continue;
        }
        // Halves of both hashes keep the name short; the manifest holds them whole.
        let url = format!("patches/{}-{}.zst", &from[7..39], &hex[..32]);
        let patch = written(out, &url, |w| create(&old, &new[..], size, w))?;
        if patch.size < full.size {
            patches.push(Patch {
                from,
                algo: "zstd-ref".into(),
                url: patch.url,
                size: patch.size,
                hash: patch.hash,
            });
        } else {
            fs::remove_file(out.path(&url))?;
        }
    }
    Ok(File {
        path: path.to_owned(),
        size,
        hash,
        full,
        patches,
    })
}

/// Writes `url` under `out` with `write`, and describes it.
fn written(
    out: &Out,
    url: &str,
    write: impl FnOnce(&mut BufWriter<fs::File>) -> std::io::Result<()>,
) -> Result<Download, Box<dyn Error>> {
    let path = out.path(url);
    write(&mut BufWriter::new(fs::File::create(&path)?))?;
    Ok(Download {
        url: url.to_owned(),
        size: fs::metadata(&path)?.len(),
        hash: hash_file(&path)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use renegade_updater::install::{Install, LAUNCHER};
    use ring::{rand::SystemRandom, signature::KeyPair};

    fn pem(kind: &str, der: &[u8]) -> String {
        let body = base64::engine::general_purpose::STANDARD.encode(der);
        format!(
            "-----BEGIN {kind}-----
{body}
-----END {kind}-----
"
        )
    }

    #[test]
    fn a_release_made_from_a_build_updates_the_version_before_it() {
        let dir =
            std::env::temp_dir().join(format!("renegade-release-tool-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let write = |path: &str, bytes: &[u8]| {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        // A: an app of 200 KB and a locale; A1 and A2 later ones; B: the app with a line
        // changed, a new file.
        // Noise, as a binary is: it hardly compresses, and a patch shows what changed.
        let mut seed = 1u32;
        let app: Vec<u8> = (0..200_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            })
            .collect();
        let changed = |at: usize, line: &[u8; 20]| {
            let mut app = app.clone();
            app[at..at + 20].copy_from_slice(line);
            app
        };
        let app_a1 = changed(10_000, b"a1 has another line.");
        let app_a2 = changed(50_000, b"a2 has a third line.");
        let app_b = changed(100_000, b"one line has changed");
        for (version, app) in [("a", &app), ("a1", &app_a1), ("a2", &app_a2), ("b", &app_b)] {
            write(&format!("{version}/renegade.dll"), app);
            write(&format!("{version}/locales/en-US.pak"), b"words");
        }
        write("b/new.bin", b"new");
        write("setup.exe", &[0; 10_000_000]);
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let mut spki = vec![
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ];
        spki.extend_from_slice(pair.public_key().as_ref());
        write("key.pem", pem("PRIVATE KEY", pkcs8.as_ref()).as_bytes());
        write("key.pub.pem", pem("PUBLIC KEY", &spki).as_bytes());
        let arg = |name: &str, value: &Path| format!("--{name}={}", value.display());
        // The three releases before it, the newest first.
        let args = vec![
            arg("public-key", &dir.join("key.pub.pem")),
            arg("build", &dir.join("b")),
            arg("previous", &dir.join("a2")),
            arg("previous", &dir.join("a1")),
            arg("previous", &dir.join("a")),
            arg("installer", &dir.join("setup.exe")),
            arg("key", &dir.join("key.pem")),
            "--version=0.2.0".into(),
            "--released=2026-12-01T10:00:00Z".into(),
            "--unsigned=yes".into(),
        ];
        let out = dir.join("out");
        run([args.clone(), vec![arg("out", &out)]].concat()).unwrap();
        // Its installer is not signed: refused unless the build is said to be unsigned.
        let signed: Vec<String> = args[..args.len() - 1].to_vec();
        assert!(run([signed, vec![arg("out", &out)]].concat()).is_err());
        // The app's key is not this one: refused.
        assert!(run([args[1..].to_vec(), vec![arg("out", &out)]].concat()).is_err());

        // Flat, for GitHub's release assets: no folders.
        assert!(
            fs::read_dir(&out)
                .unwrap()
                .all(|e| e.unwrap().path().is_file())
        );
        let raw = fs::read(out.join(release::FLAT_MANIFEST)).unwrap();
        let signature = fs::read(out.join(format!("{}.sig", release::FLAT_MANIFEST))).unwrap();
        let key: [u8; 32] = pair.public_key().as_ref().try_into().unwrap();
        let expect = Expect {
            platform: "windows-x64",
            channel: "stable",
            version: "0.1.0",
        };
        let release = release::check(&raw, &signature, &[key], &expect)
            .unwrap()
            .unwrap();
        // A one-line change: the patch is a small fraction of the full file.
        let app_entry = release
            .files
            .iter()
            .find(|f| f.path == "renegade.dll")
            .unwrap();
        assert_eq!(app_entry.patches.len(), 3);
        for patch in &app_entry.patches {
            assert!(patch.size * 10 < app_entry.full.size, "{app_entry:?}");
        }
        // Installed A updates to B, every file as built.
        let install = Install::new(dir.join("install"));
        fs::create_dir_all(dir.join("install/versions")).unwrap();
        fs::rename(dir.join("a"), install.version_dir("0.1.0")).unwrap();
        fs::write(dir.join("install/current.json"), br#"{"version":"0.1.0"}"#).unwrap();
        let plan = release::plan(&release, &install.version_dir("0.1.0"), LAUNCHER);
        assert!(!plan.installer);
        install
            .update(&release, &plan, |url| {
                Ok(fs::read(out.join(release::asset_name(url)))?)
            })
            .unwrap();
        for path in ["renegade.dll", "locales/en-US.pak", "new.bin"] {
            let built = fs::read(install.version_dir("0.2.0").join(path)).unwrap();
            assert_eq!(built, fs::read(dir.join("b").join(path)).unwrap(), "{path}");
        }

        // `--tree=yes`: the folders, every URL the manifest names at its path.
        let tree = dir.join("tree");
        run([args, vec![arg("out", &tree), "--tree=yes".into()]].concat()).unwrap();
        let raw = fs::read(tree.join("manifest.json")).unwrap();
        let signature = fs::read(tree.join("manifest.json.sig")).unwrap();
        let release = release::check(&raw, &signature, &[key], &expect)
            .unwrap()
            .unwrap();
        let urls = release
            .files
            .iter()
            .flat_map(|f| std::iter::once(&f.full.url).chain(f.patches.iter().map(|p| &p.url)));
        for url in urls.chain([&release.installer.url]) {
            assert!(tree.join(url).is_file(), "{url}");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
