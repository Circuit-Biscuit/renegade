//! The app's install directory (docs/specs/updater.md, "Install layout"): a complete directory
//! per version, a pointer to the one in use, and the steps that change it. A release is
//! assembled in `staging/`, renamed into `versions/` and only then pointed at, so a crash at any
//! step leaves the version in use whole. The launcher starts the version pointed at and rolls
//! back one that keeps failing before it becomes healthy.
//!
//! ```text
//! <install>/
//!   renegade.exe        the launcher
//!   current.json        { "version": "0.4.2", "previous": "0.4.1" }
//!   versions/
//!     0.4.1/  0.4.2/    complete versions
//!     0.4.3.bad         a version rolled back, not installed again
//!     0.4.2.healthy     a version that ran a minute
//!     0.4.2.crashes     how often it failed before that
//!   staging/            a version being assembled
//! ```

use crate::{
    Error, hash, invalid, is_part,
    patch::{apply, unpack},
    release::{Download, How, Plan, Release},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufWriter},
    path::{Path, PathBuf},
};

/// The launcher's version, for a release's `min_launcher`. One up when the launcher changes in a
/// way an older release cannot rely on.
pub const LAUNCHER: u32 = 1;
/// A version that failed this often before becoming healthy is rolled back.
const CRASHES_MAX: u32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Current {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
}

pub struct Install {
    dir: PathBuf,
}

impl Install {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The version in use and the one before it; none: nothing installed (a development build).
    pub fn current(&self) -> Option<Current> {
        serde_json::from_slice(&fs::read(self.dir.join("current.json")).ok()?).ok()
    }

    /// The directory of `version`.
    pub fn version_dir(&self, version: &str) -> PathBuf {
        self.versions().join(version)
    }

    fn versions(&self) -> PathBuf {
        self.dir.join("versions")
    }

    fn marker(&self, version: &str, kind: &str) -> PathBuf {
        self.versions().join(format!("{version}.{kind}"))
    }

    /// Whether `version` was rolled back here.
    pub fn is_bad(&self, version: &str) -> bool {
        self.marker(version, "bad").exists()
    }

    pub fn is_healthy(&self, version: &str) -> bool {
        self.marker(version, "healthy").exists()
    }

    /// `version` ran long enough: it is never rolled back for crashes now.
    pub fn mark_healthy(&self, version: &str) -> Result<(), Error> {
        fs::write(self.marker(version, "healthy"), b"")?;
        let _ = fs::remove_file(self.marker(version, "crashes"));
        Ok(())
    }

    /// `version` failed before becoming healthy: how often it has now.
    pub fn crashed(&self, version: &str) -> Result<u32, Error> {
        let path = self.marker(version, "crashes");
        let crashes = fs::read_to_string(&path)
            .ok()
            .and_then(|t| t.trim().parse::<u32>().ok())
            .unwrap_or(0)
            + 1;
        fs::write(&path, crashes.to_string())?;
        Ok(crashes)
    }

    /// Goes back from the version in use to the one before it, marking it bad so it is not
    /// installed again. False when there is none to go back to.
    pub fn roll_back(&self) -> Result<bool, Error> {
        let Some(Current {
            version,
            previous: Some(previous),
        }) = self.current()
        else {
            return Ok(false);
        };
        fs::write(self.marker(&version, "bad"), b"")?;
        self.point(&Current {
            version: previous,
            previous: None,
        })?;
        Ok(true)
    }

    /// Builds `release` in `staging/` by `plan` (from [`crate::release::plan`], not the
    /// installer), fetching what it needs with `fetch` (a URL relative to the manifest's: its
    /// bytes), then makes it the version in use, the one before it kept, older ones deleted. A
    /// patch that does not make the file signed is replaced by the full file; a full file that
    /// does not, or a fetch that fails, stops the update and leaves the version in use as it was.
    pub fn update(
        &self,
        release: &Release,
        plan: &Plan,
        mut fetch: impl FnMut(&str) -> Result<Vec<u8>, Error>,
    ) -> Result<(), Error> {
        let current = self
            .current()
            .ok_or_else(|| invalid("no version is installed"))?;
        let version = &release.version;
        if plan.installer || !is_part(version, 64) || *version == current.version {
            return Err(invalid("not an update this installs"));
        }
        if self.is_bad(version) {
            return Err(invalid(format!("version {version} was rolled back here")));
        }
        let staging = self.dir.join("staging");
        let _ = fs::remove_dir_all(&staging);
        let built = staging.join(version);
        let result = self.assemble(release, plan, &current.version, &built, &mut fetch);
        let result = result.and_then(|()| {
            // A version left here by a crash between this rename and the pointer.
            let done = self.version_dir(version);
            let _ = fs::remove_dir_all(&done);
            fs::create_dir_all(self.versions())?;
            fs::rename(&built, &done)?;
            self.point(&Current {
                version: version.clone(),
                previous: Some(current.version.clone()),
            })
        });
        let _ = fs::remove_dir_all(&staging);
        result?;
        self.clean_up();
        Ok(())
    }

    fn assemble(
        &self,
        release: &Release,
        plan: &Plan,
        from: &str,
        built: &Path,
        fetch: &mut impl FnMut(&str) -> Result<Vec<u8>, Error>,
    ) -> Result<(), Error> {
        let installed = self.version_dir(from);
        for (file, step) in release.files.iter().zip(&plan.steps) {
            if file.path != step.path {
                return Err(invalid("the plan is not this release's"));
            }
            let target = built.join(&file.path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let patched = match &step.how {
                How::Link(source) => {
                    let source = installed.join(source);
                    if fs::hard_link(&source, &target).is_err() {
                        fs::copy(&source, &target)?;
                    }
                    true
                }
                How::Patch(source, patch) => {
                    let download = Download {
                        url: patch.url.clone(),
                        size: patch.size,
                        hash: patch.hash.clone(),
                    };
                    // ponytail: the old file in memory (zstd's reference prefix, D71).
                    fetched(fetch, &download).is_ok_and(|bytes| {
                        fs::read(installed.join(source)).is_ok_and(|old| {
                            create(&target).is_ok_and(|out| {
                                apply(&old, &bytes[..], out, file.size, &file.hash).is_ok()
                            })
                        })
                    })
                }
                How::Full => false,
            };
            if !patched {
                let bytes = fetched(fetch, &file.full)?;
                unpack(&bytes[..], create(&target)?, file.size, &file.hash)?;
            }
        }
        Ok(())
    }

    /// Deletes every version but the one in use and the one before it, and their markers, but
    /// not the marks of versions rolled back. A version still running is left for next time.
    pub fn clean_up(&self) {
        let Some(current) = self.current() else {
            return;
        };
        let keep = [Some(&current.version), current.previous.as_ref()];
        let Ok(entries) = fs::read_dir(self.versions()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (version, kind) = match name.rsplit_once('.') {
                Some((v, k @ ("healthy" | "crashes" | "bad"))) => (v.to_owned(), Some(k)),
                _ => (name.clone(), None),
            };
            if keep.contains(&Some(&version)) || kind == Some("bad") {
                continue;
            }
            let _ = if kind.is_some() {
                fs::remove_file(entry.path())
            } else {
                fs::remove_dir_all(entry.path())
            };
        }
    }

    /// Replaces `current.json` whole, through a temporary file, so a crash leaves the old
    /// pointer or the new one.
    fn point(&self, current: &Current) -> Result<(), Error> {
        let path = self.dir.join("current.json");
        let temporary = path.with_extension("json.tmp");
        let text = serde_json::to_vec(current).map_err(|e| invalid(e.to_string()))?;
        {
            let file = fs::File::create(&temporary)?;
            io::Write::write_all(&mut &file, &text)?;
            file.sync_all()?;
        }
        fs::rename(&temporary, &path)?;
        Ok(())
    }
}

fn create(path: &Path) -> io::Result<BufWriter<fs::File>> {
    fs::File::create(path).map(BufWriter::new)
}

/// `download`, fetched and checked against its size and hash.
fn fetched(
    fetch: &mut impl FnMut(&str) -> Result<Vec<u8>, Error>,
    download: &Download,
) -> Result<Vec<u8>, Error> {
    let bytes = fetch(&download.url)?;
    if bytes.len() as u64 != download.size || hash(&bytes) != download.hash {
        return Err(invalid(format!(
            "`{}` is not the download signed",
            download.url
        )));
    }
    Ok(bytes)
}

/// What became of a start of a version, for [`launch`].
pub enum Run {
    /// It ran long enough to count as healthy (a minute).
    Healthy,
    /// It ended before that: successfully (another instance took over, the user closed it) or
    /// not.
    Ended { success: bool },
}

/// The launcher: starts the version in use with `run`, which waits until it is healthy or has
/// ended. A version that fails before becoming healthy is started again, and after its third
/// failure (counted across launches) rolled back to the version before it, which is started
/// instead.
pub fn launch(
    install: &Install,
    mut run: impl FnMut(&Path) -> io::Result<Run>,
) -> Result<(), Error> {
    loop {
        let current = install
            .current()
            .ok_or_else(|| invalid("no version is installed"))?;
        let version = &current.version;
        let healthy = install.is_healthy(version);
        match run(&install.version_dir(version))? {
            Run::Healthy if !healthy => install.mark_healthy(version)?,
            Run::Ended { success: false } if !healthy => {
                // ponytail: started again at once; a pause between tries if a crash loop turns
                // out to be a matter of timing.
                if install.crashed(version)? < CRASHES_MAX || install.roll_back()? {
                    continue;
                }
                return Err(invalid(format!("version {version} keeps failing")));
            }
            _ => {}
        }
        return Ok(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::{File, Patch, plan};
    use std::{cell::RefCell, collections::HashMap};

    /// A test install directory, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "renegade-install-test-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        /// Version `version` with `files`, in use.
        fn with(self, version: &str, files: &[(&str, &[u8])]) -> Self {
            let install = Install::new(self.0.clone());
            for (path, bytes) in files {
                let path = install.version_dir(version).join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, bytes).unwrap();
            }
            install
                .point(&Current {
                    version: version.into(),
                    previous: None,
                })
                .unwrap();
            self
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const OLD_APP: &[u8] = b"the app, version A, with a long body that a patch can refer to";
    const NEW_APP: &[u8] = b"the app, version B, with a long body that a patch can refer to";
    const A: &[(&str, &[u8])] = &[
        ("same.dll", b"unchanged"),
        ("renegade.dll", OLD_APP),
        ("locales/en-US.pak", b"old words"),
    ];

    /// Release B of A, and the source serving it: url to bytes.
    fn release_b() -> (Release, HashMap<String, Vec<u8>>) {
        let mut served = HashMap::new();
        let mut serve = |url: String, bytes: Vec<u8>| {
            let download = Download {
                url: url.clone(),
                size: bytes.len() as u64,
                hash: hash(&bytes),
            };
            served.insert(url, bytes);
            download
        };
        let mut files = Vec::new();
        for (path, bytes) in [
            ("same.dll", &b"unchanged"[..]),
            ("renegade.dll", NEW_APP),
            ("locales/en-US.pak", b"new words"),
            ("new.bin", b"a file B adds"),
        ] {
            let full = serve(
                format!("files/{path}.zst"),
                zstd::encode_all(bytes, 3).unwrap(),
            );
            let mut patches = Vec::new();
            if path == "renegade.dll" {
                let mut patch = Vec::new();
                crate::patch::create(OLD_APP, bytes, bytes.len() as u64, &mut patch).unwrap();
                let download = serve("patches/renegade.dll".into(), patch);
                patches.push(Patch {
                    from: hash(OLD_APP),
                    algo: "zstd-ref".into(),
                    url: download.url,
                    size: download.size,
                    hash: download.hash,
                });
            }
            files.push(File {
                path: path.into(),
                size: bytes.len() as u64,
                hash: hash(bytes),
                full,
                patches,
            });
        }
        let release = Release {
            schema: 1,
            product: "renegade".into(),
            channel: "stable".into(),
            platform: "windows-x64".into(),
            version: "0.2.0".into(),
            released: "2026-12-01T10:00:00Z".into(),
            notes_url: None,
            min_launcher: 1,
            files,
            installer: Download {
                url: "setup.exe".into(),
                size: 1 << 30,
                hash: hash(b"setup"),
            },
        };
        (release, served)
    }

    /// Updates `dir` to `release` from `served`; the URLs asked for.
    fn update(
        dir: &Dir,
        release: &Release,
        served: &HashMap<String, Vec<u8>>,
    ) -> (Result<(), Error>, Vec<String>) {
        let install = Install::new(dir.0.clone());
        let from = install.version_dir(&install.current().unwrap().version);
        let plan = plan(release, &from, LAUNCHER);
        let asked = RefCell::new(Vec::new());
        let result = install.update(release, &plan, |url| {
            asked.borrow_mut().push(url.to_owned());
            served.get(url).cloned().ok_or_else(|| invalid("not found"))
        });
        (result, asked.into_inner())
    }

    fn assert_version(dir: &Dir, version: &str, release: Option<&Release>) {
        let install = Install::new(dir.0.clone());
        assert_eq!(install.current().unwrap().version, version);
        if let Some(release) = release {
            for file in &release.files {
                let path = install.version_dir(version).join(&file.path);
                assert_eq!(crate::hash_file(&path).unwrap(), file.hash, "{}", file.path);
            }
        } else {
            for (path, bytes) in A {
                assert_eq!(
                    fs::read(install.version_dir(version).join(path)).unwrap(),
                    *bytes
                );
            }
        }
        assert!(!dir.0.join("staging").exists());
    }

    #[test]
    fn b_is_built_from_a_patched_linked_and_fetched_and_a_is_kept() {
        let dir = Dir::new("build").with("0.1.0", A);
        let (release, served) = release_b();
        let (result, asked) = update(&dir, &release, &served);
        result.unwrap();
        assert_version(&dir, "0.2.0", Some(&release));
        // The unchanged file is linked, the app patched: neither is fetched whole.
        assert_eq!(
            asked,
            [
                "patches/renegade.dll",
                "files/locales/en-US.pak.zst",
                "files/new.bin.zst"
            ]
        );
        let install = Install::new(dir.0.clone());
        assert_eq!(
            install.current().unwrap().previous.as_deref(),
            Some("0.1.0")
        );
        assert!(install.version_dir("0.1.0").exists());
    }

    #[test]
    fn a_corrupted_patch_takes_the_full_file_and_a_corrupted_full_file_leaves_a() {
        let dir = Dir::new("corrupted").with("0.1.0", A);
        let (release, mut served) = release_b();
        let mut bad = served.clone();
        bad.get_mut("files/new.bin.zst").unwrap()[5] ^= 1;
        let (result, _) = update(&dir, &release, &bad);
        assert!(result.is_err());
        assert_version(&dir, "0.1.0", None);
        assert!(!Install::new(dir.0.clone()).version_dir("0.2.0").exists());
        served.get_mut("patches/renegade.dll").unwrap()[8] ^= 1;
        let (result, asked) = update(&dir, &release, &served);
        result.unwrap();
        assert!(asked.contains(&"files/renegade.dll.zst".to_owned()));
        assert_version(&dir, "0.2.0", Some(&release));
    }

    #[test]
    fn an_update_interrupted_at_any_step_leaves_a_and_the_next_one_builds_b() {
        let dir = Dir::new("interrupted").with("0.1.0", A);
        let (release, served) = release_b();
        // The download stops halfway.
        let mut half = served.clone();
        half.remove("files/new.bin.zst");
        assert!(update(&dir, &release, &half).0.is_err());
        assert_version(&dir, "0.1.0", None);
        // A crash in assembly (a half-built staging directory), one between the rename and the
        // pointer (a B nothing points at, here a broken one), one while the pointer was written
        // (its temporary file).
        let install = Install::new(dir.0.clone());
        fs::create_dir_all(dir.0.join("staging/0.2.0")).unwrap();
        fs::write(dir.0.join("staging/0.2.0/renegade.dll"), b"half").unwrap();
        fs::create_dir_all(install.version_dir("0.2.0")).unwrap();
        fs::write(install.version_dir("0.2.0").join("renegade.dll"), b"half").unwrap();
        fs::write(dir.0.join("current.json.tmp"), b"{\"vers").unwrap();
        assert_eq!(install.current().unwrap().version, "0.1.0");
        update(&dir, &release, &served).0.unwrap();
        assert_version(&dir, "0.2.0", Some(&release));
    }

    #[test]
    fn a_version_that_fails_three_times_before_it_is_healthy_is_rolled_back() {
        let dir = Dir::new("launch").with("0.1.0", A);
        let install = Install::new(dir.0.clone());
        install.mark_healthy("0.1.0").unwrap();
        let (release, served) = release_b();
        update(&dir, &release, &served).0.unwrap();
        // B exits at once, every time: three starts, then A.
        let mut started = Vec::new();
        launch(&install, |dir| {
            let version = dir.file_name().unwrap().to_string_lossy().into_owned();
            let b = version == "0.2.0";
            started.push(version);
            Ok(if b {
                Run::Ended { success: false }
            } else {
                Run::Healthy
            })
        })
        .unwrap();
        assert_eq!(started, ["0.2.0", "0.2.0", "0.2.0", "0.1.0"]);
        assert_eq!(install.current().unwrap().version, "0.1.0");
        assert!(install.is_bad("0.2.0"));
        assert!(update(&dir, &release, &served).0.is_err());
        // A version with nothing to go back to is not started forever; one that becomes healthy
        // is never rolled back.
        let dir = Dir::new("launch-alone").with("0.1.0", A);
        let install = Install::new(dir.0.clone());
        let mut runs = 0;
        let result = launch(&install, |_| {
            runs += 1;
            Ok(Run::Ended { success: false })
        });
        assert!(result.is_err());
        assert_eq!(runs, 3);
        launch(&install, |_| Ok(Run::Healthy)).unwrap();
        assert!(install.is_healthy("0.1.0"));
        assert!(!install.marker("0.1.0", "crashes").exists());
    }

    #[test]
    fn only_the_version_in_use_and_the_one_before_are_kept() {
        let dir = Dir::new("clean").with("0.1.0", A);
        let install = Install::new(dir.0.clone());
        install.mark_healthy("0.1.0").unwrap();
        fs::write(install.marker("0.0.9", "bad"), b"").unwrap();
        let (release, served) = release_b();
        update(&dir, &release, &served).0.unwrap();
        // C, made from B: everything whole.
        let mut c = release.clone();
        c.version = "0.3.0".into();
        for file in &mut c.files {
            file.patches.clear();
        }
        update(&dir, &c, &served).0.unwrap();
        assert!(!install.version_dir("0.1.0").exists());
        assert!(!install.marker("0.1.0", "healthy").exists());
        assert!(install.version_dir("0.2.0").exists());
        assert!(install.is_bad("0.0.9"));
        assert_version(&dir, "0.3.0", Some(&c));
    }
}
