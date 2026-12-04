# Updater, packs and releases

> Crates: `renegade-updater` (with the release tool, its `release` binary), `renegade-launcher`. Milestones: M2 (packs channel), M8 (app updater, launcher, release pipeline).

## Promise

Updates arrive as small binary patches to the files that changed, not as a new download of the whole browser. When a patch is not possible, the updater falls back step by step until it reaches a full install. An update can never leave the app unable to start.

Renegade is free and open: the update source is a setting, so a fork can point its builds at its own server and key.

## Three speeds of change

| What | Size | How often | How it is delivered | Restart |
|---|---|---|---|---|
| **Packs**: filter list index, site recipes, scriptlets, model catalog | Kilobytes to a few megabytes | Hours to weeks | Signed pack files, swapped in while running | No |
| **App**: Renegade's own binaries and shell UI | Megabytes; patches usually far smaller | Per release | Per-file binary patches | Yes, at the user's convenience |
| **Engine**: the CEF/Chromium files | Hundreds of megabytes; patch size depends on the Chromium change | Every few weeks | Same mechanism as the app; the manifest does not distinguish | Yes |

Most day-to-day fixes (a site changed its ads) are pack updates and need no binary at all.

## Install layout

Each version is a complete directory. Nothing is ever patched in place.

```
<install dir>/
  renegade(.exe)            launcher: tiny, almost never changes
  current.json            { "version": "0.4.2", "previous": "0.4.1" }
  versions/
    0.4.1/                complete app + engine files
    0.4.2/                complete app + engine files
  staging/                a version being assembled; deleted on failure
```

The **launcher** reads `current.json`, starts `versions/<version>/renegade.exe`, and handles rollback. On Windows that `renegade.exe` is CEF's bootstrap executable, which loads `renegade.dll` beside it (the sandboxed form, D21); both files, and the launcher, are signed. Since it is not the file being updated, Windows file locks are not a problem.

The installer is per-user and needs no administrator rights, so the updater never needs them either.

As built (M8 slice 5, D74): `scripts/package.ps1` builds the sandboxed form and the launcher and writes `target/package/`: `Renegade/`, the layout above with one version (its `versions/<version>/` is the release tool's `--build`, and carries the third-party notices: `THIRD-PARTY-NOTICES.md`, `LICENSE`, CEF's `CREDITS.html` and `third-party-rust.txt` from `scripts/notices.py`, D179); `renegade-<version>-windows-x64-portable.zip`, the same with a `portable` file beside the launcher; and, with Inno Setup 6, `renegade-<version>-windows-x64-setup.exe` from `packaging/windows/renegade.iss`. The installer goes to `%LOCALAPPDATA%\Programs\Renegade` with no administrator rights, adds a Start menu shortcut (a desktop one if ticked) and an entry in Windows' installed apps, and writes `current.json`, keeping the version it replaces as `previous`. Uninstalling removes the install folder, what the updater added to it included; the profile stays. The portable copy's launcher passes `--profile=<its folder>\profile`. Both grant read and execute, inherited by every file, to Chromium's `chromeInstallFiles` and `lpacChromeInstallFiles` capabilities, as Chrome's installer does, or its AppContainer services (WebXR's device service, the on-device model) cannot start (S6): the installer with `icacls` once installed, the portable launcher on its own folder at each start (a zip cannot carry permissions, and a copied folder loses them; `icacls` takes about a tenth of a second). A drive without permissions only loses immersive WebXR. Only the program's own files and CEF's runtime files are packaged (no `.pdb`, `.lib`, CEF's other bootstrap executables), with `CREDITS.html`, Chromium's licence notices.

The installer's window (D170): `renegade-<version>-windows-x64-setup.exe` is `crates/renegade-installer`, Renegade's own borderless window on WebView2 (HTML on `ui/base.css`), with the Inno setup appended after a trailer and run with `/VERYSILENT`. Its screens: Agree and install (Options: folder, desktop shortcut), progress from the bytes written, and Launch Renegade / Make it your default browser (Windows' page for it, hidden when Renegade is the default already). Without WebView2 the setup runs with Inno's own wizard. `--preview` shows it without installing; `--dir=` and `--install` are for scripts.

### Default browser (D166)

The installer registers Renegade with Windows for the user who installs it (`HKEY_CURRENT_USER`, no administrator rights), so Settings › Default apps lists it:

- `Software\Clients\StartMenuInternet\Renegade`: its name, icon, `shell\open\command`, and `Capabilities` (name, description, icon, `StartMenu\StartMenuInternet`, `URLAssociations` for `http` and `https`, `FileAssociations` for `.htm`, `.html`, `.shtml`, `.xht`, `.xhtml`, `.pdf` (Chromium's PDF viewer, S5), `.svg` and `.webp`). Not `mailto`: Renegade has no mail handler.
- `Software\RegisteredApplications\Renegade`, pointing at those capabilities.
- The ProgIDs `RenegadeURL` (links) and `RenegadeHTML` (files) under `Software\Classes`, with the icon and the command `"<install dir>\renegade.exe" -- "%1"`: the launcher passes it on, and after `--` nothing reads as a switch.

Uninstalling removes every key and the value. The portable zip registers nothing; a development build neither.

Windows does not let a program make itself the default: the user picks it. Settings › General › Default browser says whether Renegade is the default (the `ProgId` of the user's choice for `http`, under `UserChoiceLatest` or `UserChoice`, is `RenegadeURL`), and its **Make default** button opens `ms-settings:defaultapps?registeredAppUser=Renegade`, Renegade's page in Windows' Settings. A copy that is not registered says only the installed Renegade can be the default. The page asks again when it gets focus back. No nudge and no welcome step: Renegade does not ask to be the default.

**Links from other programs.** Windows starts `renegade.exe -- <link or file>`. Renegade running with that profile, Chromium's process singleton hands the second start's command line to the first (`on_already_running_app_relaunch`, `EngineEvent::Relaunched`) and the second start ends (D72: not a failure). The running Renegade opens each argument as a tab at the end of the window the user was in, as the first persona, shows the first, and brings that window to the front. Not running, the arguments open as tabs after the saved session, as before. Either way each argument is untrusted and checked (`outside_url`): `http`, `https` and `file` URLs, and paths of files that exist (absolute, or relative to the folder the start came from), which become `file` URLs. Anything else (`javascript:`, `data:`, `renegade://`, `chrome://`, a bare host name) is dropped. A start with no argument only brings the window to the front.

## The manifest

One per platform and channel, at a stable URL.

```jsonc
{
  "schema": 1,
  "product": "renegade",
  "channel": "stable",
  "platform": "windows-x64",
  "version": "0.4.2",
  "released": "2026-12-01T10:00:00Z",
  "notes_url": "…/CHANGELOG.md#042",
  "min_launcher": "1",
  "files": [
    {
      "path": "renegade-app.exe",
      "size": 18234112,
      "hash": "sha256:…",
      "full": { "url": "files/…​.zst", "size": 6120331, "hash": "sha256:…" },
      "patches": [
        { "from": "sha256:<hash of this file in 0.4.1>", "algo": "zstd-ref", "url": "patches/…", "size": 48211, "hash": "sha256:…" },
        { "from": "sha256:<hash of this file in 0.4.0>", "algo": "zstd-ref", "url": "patches/…", "size": 113904, "hash": "sha256:…" }
      ]
    }
    // …one entry per file in the version directory
  ],
  "installer": { "url": "…-setup.exe", "size": 141000000, "hash": "sha256:…" }
}
```

Next to it: `manifest.json.sig`, a detached Ed25519 signature over the exact manifest bytes.

- Hashes are SHA-256, as the packs' (D70). Every URL is relative to the manifest's, a path of plain names: a release is fetched from the source the user set, never from a host a manifest names. A file's `path` is relative to the version's directory, `/` between folders, unique ignoring case.
- Unknown fields are ignored, so a release can add one without cutting older clients off; a change they cannot read raises `schema`, and they take the installer.
- Patches are keyed by the **hash of the source file**, not by version number. Any installed file with that hash can use the patch, whatever version it came from.
- The release tool emits patches from the previous three releases by default.

## The update, step by step

1. **Check.** Fetch manifest and signature. Verify the signature against the public keys compiled into the app. Bad signature or malformed manifest: stop, log, try again at the next interval. Older or equal version: stop.
2. **Plan.** For each file in the manifest, compare with the current version directory:
   - same hash → **link** (hard link, or copy where links are unavailable);
   - a patch exists whose `from` matches the current file's hash → **patch**;
   - otherwise → **full file** (zstd-compressed).
   
   If the planned download reaches three quarters of the installer, or the launcher is older than `min_launcher`, just fetch the installer.
3. **Download** into `staging/`, with resume. Verify each download's hash.
4. **Assemble** `staging/<version>/`: link, patch and unpack. Verify the hash of **every resulting file** against the manifest. Any mismatch on a patched file → discard it and fetch the full file. Any mismatch on a full file → abort the update.
5. **Commit.** Rename `staging/<version>` to `versions/<version>`, then replace `current.json` atomically (write a temporary file, flush, rename).
6. **Apply.** The running app keeps running its old version. The address bar shows a quiet "Restart to update" chip; the update also applies on the next normal start. Tabs and sessions restore after the restart.
7. **Health check.** After start, the new version marks itself healthy once it has run for a minute and shown a window.
8. **Rollback.** If a version crashes three times before becoming healthy, the launcher switches `current.json` back to `previous`, starts that, and marks the bad version so it is not retried until a newer one exists.
9. **Clean up.** Keep the current and previous versions; delete older ones.

The fallback chain in one line: **patch → full file → installer → stay on the working version.**

As built (M8 slice 3, D72): `renegade-updater::install` and the launcher, `crates/renegade-launcher`.

- **Update:** `Install::update` takes a release, its plan and a fetch function (the app fetches, through the engine's network, D22), assembles `staging/<version>/` and commits it. Downloads are held in memory, checked against size and hash, then patched or unpacked to disk (no resume yet). A version left in `versions/` by a crash between the rename and the pointer is replaced; `staging/` is emptied before and after. `current.json` is written to a temporary file, synced, then renamed over.
- **Markers,** beside the version directories: `<version>.healthy`, `<version>.crashes` (a count), `<version>.bad`. Clean-up keeps the version in use and the one before it with their markers, and every `.bad`; a version still running is left for the next clean-up.
- **The launcher** (`renegade-launcher.exe`, installed as `renegade.exe`) starts `versions/<version>/renegade.exe` with its own arguments and `RENEGADE_LAUNCHER=<its version>`, and waits up to a minute. Still running then: healthy (the stand-in for "ran a minute and showed a window"). Ended with a failure before that: counted, started again, and at the third failure (counted across launches too) rolled back to `previous`, marked bad, and that version started. A version with nothing to go back to is not started a fourth time; the reason goes to `launcher.log` beside the launcher. A healthy version is never rolled back for crashes.
- **Not built yet:** resuming downloads; the app's side (checking, the "Restart to update" chip, `update_state`), with Settings › Updates.

## Patch format

`zstd-ref`: zstd compression of the new file using the old file as a reference prefix (what the `zstd --patch-from` command does), with long-distance matching and a window covering the whole file. Applying it is a streaming zstd decompression with the old file supplied as the prefix.

Why this first: one dependency we need anyway for compressed full files, fast, streaming, low memory, and good results on files that mostly did not change.

The manifest names an `algo` per patch, so a second algorithm can be added without breaking older clients (they ignore patches they do not understand and fall back to full files). A bsdiff-family algorithm (`bidiff`) is the candidate if measurements show executables patch poorly with `zstd-ref`. Measure first.

Content-defined chunking with a chunk store was considered and deferred (D9).

As built (M8 slice 2, D71): `renegade-updater::patch`, through the `zstd` crate. `create` makes a patch at level 19 with long-distance matching, its window the smallest power of two that covers the old and the new file together (2 GiB at most). `apply` and `unpack` (a full file) decompress as a stream, counting and hashing each byte on its way out: past the size signed they stop, and a file that ends shorter or with another hash is refused. The old file is held in memory while a patch applies (the reference prefix), as `zstd --patch-from` does.

## Packs

A pack is a directory of data files plus a signed manifest, fetched over HTTPS from the packs repository (D11).

```
packs/<name>/manifest.json     { name, version, files: [{ path, size, hash }], min_app }
packs/<name>/manifest.json.sig
packs/<name>/…files
```

- Each pack has its own check interval. Changed files are fetched whole (they are small); the manifest hash check makes a no-change check one tiny request.
- A new pack version is verified, written to `profile/packs/<name>/<version>/`, then activated by an atomic pointer swap and a reload message to the subsystem that owns it. No restart.
- A pack that fails to load in its subsystem (parse error, validator rejection) is rolled back to the previous version automatically.
- Packs are signed with their own key, separate from the app update key.
- Seed copies of every pack ship inside the app so the first run works offline.

As built (M2 slice 4, D39): `renegade-updater` checks a manifest and installs a version; the app (`crates/renegade-app/src/packs.rs`) fetches through the engine's network, with no cookies. The packs live in the private repository `flamacore/renegade-packs`, a folder each, and its **Sign packs** workflow (Linux, started by hand) writes and signs the manifest of each pack that changed, its version one up (`tools/sign.py`, Python's standard library and `openssl`).

- **The manifest:** `{ name, version, files: [{ path, size, hash: "sha256:…" }], min_app? }`, with `manifest.json.sig` beside it: Ed25519 over its exact bytes, checked with the `ring` crate against the key compiled in (`packaging/signing/pack-signing.pub.pem`). A file's name is a plain name: no folders, no Windows device name (`con`, `nul`, `com1`…, with any extension), no trailing dot. A manifest is 64 KB at most, a file 32 MB, a pack 100 files. `min_app` refuses a version this Renegade is too old for.
- **The check:** at start and every six hours as pages load, while Settings › Shield › Packs › **Update packs** is on, the app asks for each pack's manifest and signature. Each seed copy carries the packs repository's version whose files it is (`SEEDS`, raised when the seed copies are refreshed). Only a version newer than both the version installed and the seed's is taken, so an older signed version cannot be played back. A version installed earlier that is not newer than this build's seed is not used. For a version that is newer, signed and readable, the app fetches the files that changed: a file whose hash matches the version in use, or the seed copy, is not fetched. Each file is checked against its size and hash, and nothing is written on a mismatch.
- **Install:** the version goes to `profile/packs/<name>/<version>/` (through a `.part` folder) and becomes the one in use through `current.json`, replaced whole. Two versions are kept.
- **Activation:** Shield's data (`shield-core`, except its recipe limits, wall loaders and script stand-ins) and the site fixes (`sites`) are loaded at once. `lists`, `search`, `consent` and `destinations` load at the next start, as their subsystems read them only then. So does `crlset` (D150): at each start, before the engine starts, the app writes its CRLSet to `<profile>/engine/CertificateRevocation/<sequence>/` (`crl-set` and a component `manifest.json`), where Chromium's CRLSet component loads it; a CRLSet that fails to decode rolls back like any pack, and a failure to write costs the revocation data, not the start. The pack's file is refreshed from Google's published CRLSet by `scripts/crlset.py`, a maintainer step.
- **Roll back:** a version that fails to load (a file missing, a parse error, a recipe the validator refuses) is rolled back, at start or at once, to the version before it or the seed copy. It is marked (`<version>.bad`) and never installed again. Settings › Shield › Packs shows each pack's version in use and its last error.
- **The source:** `SOURCE` in `packs.rs` is the public packs repository's `main` branch, `https://raw.githubusercontent.com/flamacore/renegade-packs/main/` (D168; ARCHITECTURE §12 names the host). Until the repository went public it was empty, and Renegade ran on its seed copies. `--packs-source=<URL>` points a run at another source, such as a local server for a check. A pack the repository has no folder for fails its check (404) and shows that error in Settings › Shield › Packs; the seed copy stays in use.
- **Not built:**
  - per-pack check intervals (one for all);
  - `scriptlets.json` from a pack: the renderer reads the copy built in (D28), so the packs repository leaves it out.

Filter lists themselves (EasyList and the rest) are fetched from their own publishers, as their licences and maintainers expect; the `lists` pack is the index of what to fetch and where the mirrors are.

## Signing

Two independent things. Do not confuse them.

### 1. Update signing (the trust anchor)

- **Ed25519.** The private key signs manifests. The public key is compiled into the app from `packaging/signing/update-signing.pub.pem`, along with one **next key** so a rotation can be announced by an update signed with the current key.
- The private key never enters the repository. In CI it is a repository secret; on a developer machine it lives outside the working tree. See [SECURITY.md](../../SECURITY.md).
- This check is what makes a download trustworthy. It does not depend on the OS, on TLS, or on the hosting provider being honest.

### 2. Code signing (the OS's view of the binaries)

- **Windows:** Authenticode. For now a **self-signed certificate** (D10) created by `scripts/new-signing-keys.ps1`; its public half is in `packaging/signing/`. A self-signed signature does not stop the SmartScreen warning, and the README says so. It does let the updater check that a downloaded executable carries the expected signer, as a second line behind the manifest hash.

As built (M8 slice 7, D130): `scripts/sign.ps1` signs with SHA-256 through PowerShell's `Set-AuthenticodeSignature` (no Windows SDK), with the certificate in the current user's store that `scripts/new-signing-keys.ps1` made, or with `-Pfx` one exported with its private key (its password in `RENEGADE_SIGNING_PASSWORD`); a certificate other than `packaging/signing/renegade-selfsigned.cer` is refused. `scripts/package.ps1 -Sign` signs the launcher and the installer, after the build (and so after `build-sandboxed.ps1` writes the icon into the bootstrap). It does not sign `versions/<v>/renegade.exe` and `renegade.dll`: CEF's bootstrap exits at start (0x80000003) when either carries a signature Windows does not trust, checked on a sandboxed release build with a throwaway self-signed certificate. They are signed once the certificate is a trusted one, after the icon step. The pin is `renegade-updater::authenticode::verify`: the PE file's Authenticode digest, the signed attributes' message digest, and an RSA PKCS #1 SHA-256 signature by the pinned certificate's key, checked with `ring`; the certificates the file carries, their dates and timestamps are not looked at (the pin is the key). The release tool refuses an installer the pinned key did not sign (`--signer=<certificate>` for a fork's, `--unsigned=yes` for a development build). The app runs no installer yet; when it does, it calls the same check first.
- **macOS:** ad-hoc signature for now. Developer ID and notarisation later.
- **Linux:** none; the manifest signature covers it.

Because patches reproduce files byte for byte, a signed binary is still correctly signed after being rebuilt from a patch.

When a purchased certificate arrives, only the certificate changes. The process stays.

## Release pipeline

Modelled on the organisation's existing projects.

1. Add a `## [x.y.z]` section to `CHANGELOG.md`. It becomes the release notes.
2. `scripts/bump.ps1 x.y.z` sets the workspace version, commits and tags.
3. Pushing to `main` with a new version triggers the **Release** workflow: build each platform → sign binaries → run the release tool → publish.
4. The release tool (`cargo run --release -p renegade-updater --bin release`) takes the new build directory and the previous releases' file sets, and produces: compressed full files, patches from the last three releases, the installer entry, the manifest and its signature.
5. Pushes that do not change the version run **CI** only: format, lint, test, build.

As built (M8 slice 4, D73): the release tool takes `--build` (the new version's directory), up to three `--previous` directories, `--installer`, `--key` (the update key's private half, a PKCS #8 PEM as `scripts/new-signing-keys.ps1` writes it), `--version`, `--released` and `--out`. It writes (flat by default since D169, see Hosting; `--tree=yes` for these folders) `files/<sha256 hex>.zst` per file, `patches/<half of the old hash>-<half of the new hash>.zst` from each earlier version's file at the same path that differs (kept only when smaller than the full file), the installer, `manifest.json` (pretty-printed) and `manifest.json.sig`. Before writing the manifest it checks it as the app will, against the update key compiled in (`--public-key` for a fork's). Names are content hashes, so several releases share one folder on the host. It prints each file's size, compressed size and smallest patch. Compressing the engine's DLL (295 MB) at level 19 takes about two and a half minutes.

As built (M8 slice 8, D131): `scripts/bump.ps1 x.y.z` refuses a version that is not above the current one, uncommitted changes, an empty Unreleased section or an existing tag; it sets the version in both workspaces (the root and `renegade-sandboxed`, D21) and their lock files, turns the Unreleased entries into `## [x.y.z] - <date>`, commits `chore(release): x.y.z` and tags `vx.y.z`, pushing nothing. `.github/workflows/release.yml` is started by hand on that tag (`gh workflow run release.yml --ref vx.y.z`), and stays by hand now the repository is public, since a runner builds on stock CEF without the codecs that public releases ship with (D149, D168): it checks the tag matches the version and the three secrets are set (`UPDATE_SIGNING_KEY`, `AUTHENTICODE_PFX` base64, `AUTHENTICODE_PASSWORD`), runs `package.ps1 -Release -Sign`, takes the last three published releases' builds from their portable zips as `--previous`, runs the release tool, and makes a **draft** GitHub release of the tag with the portable zip and the release tool's flat output (the installer, every full file and patch, the manifest and its signature) as its assets. The owner publishes the draft. Pull requests and pushes to `main` run **CI** (`ci.yml`). Until the Release workflow can build on our own engine, a public release is packaged locally (`scripts/package.ps1 -Release -Sign` with `CEF_PATH` on that engine) and its installer and portable zip are uploaded to the tag's GitHub release by hand; v0.1.0 is one (D168).

Hosting (D169): GitHub release assets for binaries, patches and manifests. The repository is public (D168), so they download without a token. Release assets have no folders, so the release tool writes its output **flat** by default: each path of the update tree under one asset name, `renegade_updater::release::asset_name` (`files/<hash>.zst` is `update__files__<hash>.zst`, `patches/<a>-<b>.zst` is `update__patches__<a>-<b>.zst`: a path in a folder starts with `update__`). GitHub keeps letters, digits, `.`, `-` and `_` in an asset name and rewrites the rest, a leading or trailing `.` too, so `/` becomes `__` and any other byte but a letter, digit, `-` or inner `.` becomes `_` and two hex digits; every `_` starts one of those two, so no two paths share a name. The manifest and its signature are `update-manifest.json` and `update-manifest.json.sig` (`manifest.json` in `--tree=yes` folders), and the installer keeps its name. GitHub lists a release's assets by name, without case, so the installer and the portable zip (`renegade-…`) come first and the updater's assets after them; 0.1.1 used `manifest.json` and unprefixed names, and was never downloaded. The manifest itself is unchanged: its URLs are still the tree's paths, so `--tree=yes` writes the folders for a server of one's own (a fork's, or a local one for a check). Each release carries its own full files and its patches from the three releases before it, so a client fetches everything from one release.

The client, for Renegade's own source (no override): `manifest.json` and `manifest.json.sig` from `https://github.com/flamacore/renegade/releases/latest/download/` (the newest published release that is not a draft or pre-release), and each file and patch the plan names from `https://github.com/flamacore/renegade/releases/download/v<the manifest's version>/<asset name>`. GitHub answers both with a redirect (302) to its asset host, `release-assets.githubusercontent.com` (checked with `curl -I` on 2026-11-30); the engine's `fetch` follows redirects (it does not set `UR_FLAG_STOP_ON_REDIRECT`, only the requester does, D75). Nothing about trust changes: the manifest's signature against the update key compiled in, each download's size and hash against the manifest, and the installer's signer (D130), not the host or TLS. The repositories moved from the company's GitHub organisation to `flamacore` on 2026-12-04 (D180): copies up to 0.1.8 still ask the old address, and GitHub redirects it (301) to the new one, which the engine's `fetch` follows like the asset redirect; the update key is unchanged, so their signature check passes. A release published between the two manifest fetches fails the signature check, and the next check takes it. An override (`updates.source`) is asked at its own paths, the folder layout. v0.1.0 has no manifest among its assets and was built before this, so it never updates itself: its users install the next version by hand once.

## Settings

Settings › Updates: channel (stable / beta), check now, automatic (default) / notify only / off, the update source URL and public key (for forks), current and previous version with a manual "roll back".

As built (M8 slice 9, D132; the built-in source D169): `crates/renegade-app/src/updates.rs` and `ui/pages/updates.js`. Settings › Updates shows the version and where the check stands, Check now, Automatic / Ask first / Off (`updates.mode`), and the update source with its public key (`updates.source`, `updates.key`; both or neither, `https` or a loopback address, a key that parses). The check fetches `manifest.json` and `manifest.json.sig` from the source through the engine's network, at the first page start then daily (not when Off), and checks them with `release::check` against the source's key (the built-in update key without an override). In a copy the launcher started (`RENEGADE_LAUNCHER`, the install folder three levels above the executable), a newer release is planned on a worker thread; Automatic then fetches what the plan names, Ask first waits for Install. The worker builds it with `Install::update`, whose fetch reads what was fetched: a URL it asks for that was not (a patch that failed, so its full file) is fetched and the build tried again, three rounds at most. Fetched files are held in memory until built. When built, "Restart now" restarts through the launcher, which starts the new version. A copy not installed, or a release that needs the installer, is reported, not acted on: the app runs no installer yet (when it does, it checks the signer first, D130). Not yet: the beta channel, the manual roll back, `update_state` in `renegade.db` (the state lives in memory and `current.json`).

## Mobile

App stores deliver the app. Packs update exactly as on desktop.

## Data

`update_state` in `renegade.db`: last check, last result, pending version, failed versions. `current.json` and the version directories are the source of truth for what is installed.

## Acceptance

`renegade-updater` is tested with local directories and a local file server; no real network.

- From a fixture "version A" directory and a manifest for "version B", the updater builds B, and every file's hash matches the manifest.
- Unchanged files are linked, not downloaded: the test server sees no request for them.
- A manifest with a bad signature is rejected and nothing is written.
- A corrupted patch is detected, and the full file is fetched instead; a corrupted full file aborts the update and leaves A running.
- Interrupting the process at each step (download, assemble, commit) and restarting leaves either A or B intact, never a mix.
- A "version B" that exits immediately three times causes the launcher to start A again.
- A patch with an unknown `algo` is ignored and the full file is used.
- `tools/release` output for a one-line source change produces a patch for the main binary that is a small fraction of the full file. Record the measured sizes in this document. Measured (M8 slice 4, a debug build of the plain executable, one log line changed): `renegade.exe` 15,002,624 bytes, full file 3,732,804 bytes compressed, patch **1,978 bytes**; `libcef.dll` unchanged (294,751,232 bytes, 96,414,051 compressed), linked, not fetched. Release builds over three consecutive releases are M8's last task.
- A pack with a bad signature is rejected; a pack that fails to parse rolls back to the previous version without a restart.
