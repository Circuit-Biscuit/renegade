# AGENTS.md

Instructions for any AI agent or human working in this repository. Read this file fully before changing anything.

## What this is

**Renegade** is a web browser. Rust shell, Chromium (CEF) renderer on Windows, GeckoView on Android. Its promises: no ads, no trackers, no cookie banners, a fake identity for every site that asks, a different account in every tab, and an optional local AI that keeps all of that working.

Most of the plan is built. Milestones M0 to M10 are done (M8 short of the owner's signing and first release): the shell, Shield's ad and tracker blocking, personas, the address bar and tabs, the vault, the AI, updates, extensions and the nudges. M12 (our own engine build) and M13 (Android, then iOS) have started; M11 (macOS and Linux) waits for the owner's test round. [docs/ROADMAP.md](docs/ROADMAP.md)'s **Status** block says what is finished, half-done and next, so read it before you pick up a task. `spikes/` holds throwaway code that tested the plan against the real engine, and `docs/spikes/` holds what it found.

## Read before you work

| Read | When |
|---|---|
| [docs/ROADMAP.md](docs/ROADMAP.md) | Always. The **Status** block at the top says where the project is and what is next. |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Always, once. Crate layout, engine boundary, request pipeline, glossary. |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Before proposing a change of approach. Check the open questions. |
| The spec for your feature in [docs/specs/](docs/specs/) | Before writing code for it. |
| The findings in [docs/spikes/](docs/spikes/) | Before touching the engine. They say what CEF really does, with exact API names and the traps. |
| [SECURITY.md](SECURITY.md) | Before touching signing, the vault, injected scripts or the AI pipeline. |

## Rules

### 1. This repository will be public
Never commit: private keys, certificates with private keys (`.pfx`, `.p12`, `.key`, `.pem`), API keys, tokens, passwords, `.env` files, personal names, e-mail addresses, machine names, or absolute local paths. Signing keys live outside the repository; see [SECURITY.md](SECURITY.md). If you find a secret in the history, stop and tell the owner; do not try to rewrite history yourself.

One exception: the owner's name, postal address and e-mail appear where the law requires them, in `site/impressum.html` (§ 5 DDG, § 18 MStV) and `site/privacy.html` (Art. 13 GDPR), and the name alone as the copyright holder, the installer's publisher and the code-signing certificate's subject (D180). Nowhere else.

### 2. Docs change with the code, in the same commit
- Behaviour changed → update the spec in `docs/specs/`.
- A feature's state changed → update the **Feature status** table in `README.md`. The README must always describe the app as it is today.
- Anything user-visible → add a line under `## [Unreleased]` in `CHANGELOG.md`.
- A milestone task finished → tick it in `docs/ROADMAP.md` and update the Status block.
- An assumption marked ⚠ was confirmed or refuted → fix the doc and record it in `docs/DECISIONS.md`.

A change that leaves the docs describing something else is not finished.

### 3. Respect the engine boundary
Only `renegade-engine-cef` and `renegade-app` may depend on `cef` or contain FFI `unsafe` (`crates/renegade-sandboxed` only re-exports the app's entry point, D21). `crates/renegade-ffi` holds the `unsafe` UniFFI's macros generate for the mobile apps and none of its own (`#![deny(unsafe_code)]`, D151). Every other crate must build and pass its tests on a machine with no CEF binaries, using `FakeEngine` from `renegade-engine`.

### 4. If it names a website, it is data
YouTube response fields, cookie-banner selectors, model names, nudge targets: all of it goes in a **pack** (`packs/`), not in Rust. Rust implements mechanisms; packs say where to aim them. The only exception is test fixtures.

### 5. Reuse before you write
Check, in order: does this need to exist; is it already in this repository; does the standard library do it; does a dependency we already have do it. Filter parsing, scriptlets, cookie-banner rules and compression are solved problems (see D4 in DECISIONS). Add a dependency only when it replaces real work, pin its exact version, and check that its licence can be combined with Renegade's, AGPL-3.0-or-later (D24).

### 6. Build the smallest thing that works
No trait with one implementation, no config for a value that never changes, no crate before its milestone, no scaffolding "for later". If you took a deliberate shortcut, leave a comment that names the limit and the upgrade path.

Never simplify away: input validation at trust boundaries, signature checks, error handling that prevents data loss, or anything a spec marks as a security requirement.

### 7. Every block needs a way back
Any feature that blocks, hides or rewrites must record its action in the page ledger and define its milder variants (the ladder). A page the user cannot use is a bug, whatever the reason. See [docs/specs/shield.md](docs/specs/shield.md).

### 8. Never break the web platform
WebGPU, WebGL, WASM, WebRTC and friends must keep working at full speed. Privacy features change what identifiers report; they do not remove capability. See [ARCHITECTURE §3](docs/ARCHITECTURE.md#3-web-platform-guarantee).

### 9. AI output is never code, and page content is never trusted
Model output is parsed into the recipe vocabulary and validated before use. Nothing a web page says may change what the AI is allowed to do. Features that send page content to a model ask for consent first, and say where the content goes. See [docs/specs/ai.md](docs/specs/ai.md) and [docs/specs/recipes.md](docs/specs/recipes.md).

### 10. No telemetry, no new phone-home
Renegade does not report anything to anyone. Every outbound connection the app itself makes is listed in [ARCHITECTURE §12](docs/ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network). Adding one requires a row in that table and an off switch.

### 11. Tests
- Non-trivial logic gets a test in the same change: a ranking rule, a parser, a validator, a patcher, anything with a branch that matters.
- Site behaviour is tested against recorded fixtures in `tests/fixtures/`, never against the live web in CI.
- Each spec ends with **Acceptance** items. A feature is done when those pass.

### 12. Do not guess about the engine
CEF behaviour that is not confirmed is marked ⚠ in the docs. Confirm it with a spike and write the finding down before building on it. If the docs and reality disagree, reality wins and the docs get fixed.

## Working conventions

- **Language:** Rust, stable toolchain, current edition. `cargo fmt` and `cargo clippy --workspace -- -D warnings` clean before every commit.
- **Errors:** `thiserror` in library crates, `anyhow` only in the binary and tools. No `unwrap()` outside tests, except on values that were just checked.
- **Async:** Tokio in the browser process. Never block a CEF UI or IO thread.
- **Commits:** [Conventional Commits](https://www.conventionalcommits.org) (`feat(shield): …`, `fix(nav): …`, `docs: …`). One logical change per commit.
- **Branches:** work on a branch, open a pull request into `main`. `main` always builds.
- **Versions:** SemVer in the workspace `Cargo.toml`. A version bump plus a matching `CHANGELOG.md` section is what triggers a release (from M8).
- **Writing:** plain, direct English in docs and UI text. Say what the thing does. Keep the playful voice for product copy, not for specs.

## Commands

Windows x64 only for now. Needs the MSVC C++ build tools, CMake and Ninja on `PATH`. The first build downloads CEF (about 175 MB) into `.cef/` and compiles CEF's C++ wrapper; set `CEF_PATH` to share one download between checkouts. Keep the checkout's path to 70 characters or fewer: MSVC fails with error C1083 on the wrapper's object files once their full path passes 260 characters, Windows' long-path setting or not. `rust-toolchain.toml` pins the Rust version.

```sh
cargo build                                     # debug build; CEF's runtime files are copied next to target/debug/renegade.exe
cargo run -p renegade-app                       # run the browser: a new tab; renegade://test/ is the hand-check page, renegade://test/everyday the everyday basics
cargo run -p renegade-app -- --profile=profile https://example.org/   # a profile in the repo (git-ignored), your own URLs
cargo run -p renegade-app -- --safe-mode         # a start without the user stylesheet (<profile>/user.css, D118)
cargo run -p renegade-app -- --packs-source=http://127.0.0.1:8000/   # packs from a local copy of the packs repository (python -m http.server there), signed with the pack key
cargo run -p renegade-shield --bin fixture -- profile\reports\<report> <name>   # a page report (the flag button) into tests/fixtures/shield/<name>
cargo run -p renegade-shield --bin standins -- <uBlock Origin checkout> <its version>   # packs/shield-core/stand-ins.json from uBO's stand-ins
cargo run -p renegade-shield --bin scriptlets -- <uBlock Origin checkout> <its version>   # packs/shield-core/scriptlets.json from uBO's scriptlets
cargo test --workspace                          # all tests
powershell -ExecutionPolicy Bypass -File scripts\bump.ps1 x.y.z   # a release's version: both workspaces, lock files, CHANGELOG section, commit and tag vx.y.z (then gh workflow run release.yml --ref vx.y.z, D131)
cargo run --release -p renegade-updater --bin release -- --build=<dir> --previous=<dir> --installer=<file> --key=<private key PEM> --version=x.y.z --released=<time> --out=<dir>   # a release: full files, patches, signed manifest, flat as GitHub release assets (--tree=yes for folders, a local server's; docs/specs/updater.md, D169)
python -m http.server 8000 --bind 127.0.0.1     # then http://127.0.0.1:8000/tests/agent/ in Renegade: the page agent's check (tests/agent/README.md)
powershell -ExecutionPolicy Bypass -File scripts\build-sandboxed.ps1   # the sandboxed form (what ships): target\sandboxed\debug\renegade.exe; -Release for release
powershell -ExecutionPolicy Bypass -File scripts\build-engine.ps1 -Dir C:\cef   # our own CEF with the codecs (M12, D149), outside the repo; 60 GB free (peak ~45), ~8 h on 16 cores, 0.4 GB kept; needs SDK 10.0.28000 with Debugging Tools; then $env:CEF_PATH='C:\cef\cef' (docs/specs/engine-build.md, its traps)
powershell -ExecutionPolicy Bypass -File scripts\build-engine.ps1 -Dir C:\cef -Keep   # the same, keeping the checkout (~42 GB; a rerun without change ~16 min) so a rerun after a change to patches/engine/*.patch rebuilds only what it touches (D155); -Jobs 10 for at most 10 compile jobs at below-normal priority
powershell -ExecutionPolicy Bypass -File tests\platform\engine-check.ps1   # what the engine of target\debug\renegade.exe reports through DevTools (codecs; each engine patch adds rows); -Stock for stock CEF
python scripts/notices.py <out file>           # the Rust crates' licences (D179), as scripts\package.ps1 puts them beside renegade.exe (renegade://licences/rust)
python scripts/contrast.py                      # after changing a colour token in ui/base.css or ui/light.css: WCAG contrast of every pair, both themes
python scripts/translate-models.py [folder]     # the translate pack's models.json and bergamot-translator.js from Mozilla's Remote Settings (default packs/translate; before a release, and in the packs repository, D177)
python scripts/crlset.py [folder]               # the crlset pack's file from Google's published CRLSet (default packs/crlset; before a release, and in the packs repository, D150)
cargo run -p renegade-installer -- --preview      # the installer's window without installing (=options, =progress, =done, =error for each screen; D170)
python scripts/icon.py                          # after changing ui/logo.svg: packaging/windows/renegade.ico and .res (needs Pillow, and Edge or Chrome)
powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -Release   # target\package\: the install layout, the portable zip, and the installer if Inno Setup 6 is installed; -Sign signs the launcher and installer (scripts\sign.ps1, D130)
powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -Release -Sign   # a public release, built locally with $env:CEF_PATH on our own engine (D149): release.yml stays by hand, since a runner has only stock CEF (D168); then the release tool above with --build=target\package\Renegade\versions\x.y.z, the installer, --previous=<the last three releases' versions\x.y.z, from their portable zips> and --out=target\update
gh release create vx.y.z --draft --title "Renegade x.y.z" --notes-file <its CHANGELOG section> target\package\renegade-x.y.z-windows-x64-portable.zip target\update\*   # the public release's assets: the portable zip and the flat update tree (installer, files, patches, manifest); then gh release edit vx.y.z --draft=false, after which installed copies find it (D169)
cargo test -p renegade-engine -p renegade-recipes -p renegade-store -p renegade-shield -p renegade-personas -p renegade-nav -p renegade-updater -p renegade-launcher -p renegade-vault -p renegade-ffi   # the crates that need no CEF (the store and ring need a C compiler)
cargo build -p renegade-ffi && cargo run -p renegade-ffi --features bindgen --bin uniffi-bindgen -- generate --library target/debug/renegade_ffi.dll --language kotlin --no-format --out-dir target/kotlin   # the Kotlin bindings for the Android app (D151); no Android SDK needed
cargo build -p renegade-ffi && cargo run -p renegade-ffi --features bindgen --bin uniffi-bindgen -- generate --library target/debug/renegade_ffi.dll --language swift --no-format --out-dir target/swift   # the Swift bindings for iOS (D153): renegade_ffi.swift, the C header and module map; no Mac needed
android\gradlew.bat -p android assembleDebug    # the Android app (docs/specs/android.md): needs JAVA_HOME (17+), ANDROID_HOME, cargo-ndk and the two Android Rust targets; builds the Rust library and its bindings first. In a Developer PowerShell on Windows (else LNK1181)
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
```

Without `--profile` the profile is `%LOCALAPPDATA%\Renegade\profile`. One running instance per profile. Settings and the saved tabs are in `<profile>/renegade.db`; delete the profile folder to start fresh (the welcome page shows again). Renegade logs to `<profile>/logs/renegade.log` (and stderr); `RENEGADE_LOG=debug` (or `trace`) adds the engine's focus and window decisions, and Chromium's own `logs/engine.log`. At debug the logs may hold URLs and titles. The idle network check: `powershell -ExecutionPolicy Bypass -File tests\platform\idle-capture.ps1 -Minutes 10` (`-Exe` picks another build). Before a release, run all of [tests/platform/README.md](tests/platform/README.md) on the sandboxed release build: the idle check and the web platform pages.

The M0 spikes still run, from `spikes/`, outside the workspace: `cargo run -- --spike=s1` (`s1` … `s8`; add `--quit-after=30` to close by itself). They are throwaway: the conventions here do not apply to them.

CI (`.github/workflows/ci.yml`) runs the same checks: fmt, clippy and tests for the whole workspace on Windows, and for the crates without CEF on Linux. It runs on every pull request and every push to `main` (and by hand: `gh workflow run ci.yml --ref <branch>`). Before a pull request is merged, run locally as well and state in the pull request: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`. The sandboxed build (`powershell -ExecutionPolicy Bypass -File scripts\build-sandboxed.ps1`), [tests/platform/README.md](tests/platform/README.md) and the owner's hand checks run at the end of a milestone, not for every pull request. The owner's hand checks are one list, [tests/hand-check.md](tests/hand-check.md): a feature merged without a check in the running app goes there, not into a separate note: development goes fast, and bugs are fixed as they are found. Tests run offline: site behaviour is checked against `tests/fixtures/` ([tests/fixtures/README.md](tests/fixtures/README.md)). A pull request is merged only when those checks pass.

Keep this section current: if a command changes, change it here.

## Definition of done

- [ ] The spec's acceptance items for this change pass.
- [ ] Tests added for new logic; `cargo test --workspace` passes.
- [ ] `cargo fmt` and `cargo clippy` clean.
- [ ] Spec, README feature status, CHANGELOG and ROADMAP updated where they apply.
- [ ] No secrets, personal data or local paths in the diff.
- [ ] Site-specific knowledge is in a pack, not in Rust.
- [ ] Anything that blocks or rewrites records to the ledger and has a ladder.

## Handing off

When you stop, update the **Status** block in `docs/ROADMAP.md`: what you finished, what is half-done and where, what you learned that the docs did not say. The next agent starts from that block, not from your conversation.
