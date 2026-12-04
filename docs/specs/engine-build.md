# Our own engine build

> Milestone M12. Decisions: D2, D20, D33, D36, D37, D149. Findings: [S7](../spikes/S7-media.md) (codecs), [S2](../spikes/S2-network-control.md) (DNS aliases).

Renegade ships on stock CEF until this build replaces it. Stock CEF has no H.264, HEVC or AAC, so Vimeo, Twitch, Instagram and most embedded and social video do not play (S7). The first task of M12 is a CEF built from the same source the `cef` crate is generated for, with the proprietary codecs turned on. The other M12 tasks (below) are patches on top of that build.

## What it builds

`scripts/build-engine.ps1 -Dir <dir>` builds the CEF the `cef` crate expects, with codecs:

| | |
|---|---|
| CEF | `156.0.31`, commit `e603d97`, branch `8078`, Chromium `156.0.8078.100`: the four pins at the top of the script. The `cef` crate's bindings are generated for that exact commit, so the build must match it; the script refuses if `Cargo.lock`'s `cef-dll-sys` names another CEF version. |
| GN defines | `is_official_build=true` (CEF's own release builds, [Automated build setup][auto]); `symbol_level=0 blink_symbol_level=0` (no debug symbols, for disk and time); `proprietary_codecs=true ffmpeg_branding=Chrome` (H.264, HEVC, AAC; D36); `enable_widevine=true` (Widevine stays fetchable through the component updater; D36); `use_official_google_api_keys=false` (no Google API keys; D20). |
| How | CEF's `automate-git.py` ([Automated build setup][auto], [Branches and building][branches]), fetched from branch `8078`, run twice with `--branch=8078 --checkout=e603d97 --x64-build --no-debug-build --minimal-distrib-only --no-distrib-docs --no-chromium-history --with-pgo-profiles --build-target=cefsimple`: first `--no-build --no-distrib` (the checkout), then `--no-update --force-build` (the build and the distribution). Before the first, the script writes `chromium\.gclient` itself (`automate-git.py` keeps one that exists): its spec plus `checkout_configuration: 'small'`, Chromium's own switch for skipping test data and benchmarks (Chromium's `DEPS`). Android, ChromeOS and Fuchsia are off by default on Windows (`checkout_android` and the rest are false unless `.gclient` sets `target_os`). NaCl needs nothing: Chromium 156 has none (no `checkout_nacl` in its `DEPS`, no `components/nacl`). `cefsimple` is the smallest target the distribution builds with (plus CEF's `bootstrap`, which `automate-git.py` adds); no `cefclient`, no tests. |
| Output | `<dir>\cef\156.0.31\cef_windows_x86_64\`: CEF's minimal binary distribution laid out as the `cef` crate's own download is (`Release` and `Resources` merged, beside `cmake`, `include`, `libcef_dll`, `CMakeLists.txt`, `CREDITS.html`), with the `archive.json` that `cef-dll-sys` reads its version from. |

Google services and reporting stay off at run time as D20 does it (switches, features, the component updater pointed at a closed port), unchanged; removing them from the build is a later task (below).

Confirmed by the first run (2026-11-29): the "small" checkout holds all CEF needs, `--checkout=` takes the short commit hash, the GN defines above combine without an error, and the distribution comes out as `cef_binary_156.0.31+ge603d97+chromium-156.0.8078.100_windows64_minimal`, the name the script expects.

## First run (2026-11-29)

On a desktop with 16 cores, 64 GB of RAM and a spinning-disk data drive, Visual Studio 2022 17.13 (the script's `GYP_MSVS_VERSION=2022`), Windows SDK 10.0.28000.1839:

| | |
|---|---|
| Result | Built. `cargo build -p renegade-app` with `CEF_PATH` at it links and runs. On https://example.org/ in Renegade, `canPlayType` answers `probably` for H.264 baseline (`avc1.42E01E`) and high (`avc1.640028`), AAC (`mp4a.40.2`) and HEVC (`hvc1.1.6.L93.B0`); `MediaSource.isTypeSupported` is `true` for H.264 with AAC, H.264 high and HEVC; VP9, AV1 and Opus still `true`. The stock build answers none of the proprietary ones (S7). Checked through `--remote-debugging-port` (`Runtime.evaluate`), not yet by playing a video. |
| Disk | **Peak about 45 GB** (the drive's free space, sampled every two minutes, fell from 103 GB to 58 GB, at the end of the compile). **0.4 GB kept** (the distribution). |
| Time | About 1 hour for the checkout (on a fast line), about 7 hours for the compile and the distribution, so about 8 hours in all, not counting the stops below. |

Traps met, each fixed in the script or written here:

- **The SDK's Debugging Tools.** Chromium 156 needs the Windows SDK 10.0.28000 (`build/toolchain/win/setup_toolchain.py`, `build/vs_toolchain.py`, `base/win/windows_version.cc`) and fails only at `gn gen`, hours in, without it. Installing that SDK does not add its Debugging Tools unless ticked. `vs_toolchain.py` only needs a `dbghelp.dll` in `Windows Kits\10\Debuggers\x64` (it copies it into the build; any SDK's Debugging Tools do; `msdia140.dll` comes from Visual Studio's DIA SDK). The script refuses before any download when either is missing.
- **`.PY` in `PATHEXT`.** Python's installer can put `.PY` first; `gclient` then resolves to `gclient.py`, which Windows opens in the `.py` file's editor, and `gclient sync` "succeeds" with no checkout (`Not a valid git checkout: …\chromium\src`). The script drops `.PY` and `.PYW` from its own `PATHEXT`.
- **MIDL output.** Chromium checks the output of Windows' MIDL compiler against copies in `third_party\win_build_output\midl` and fails the build on any difference. With SDK 10.0.28000.1839 two type libraries differ by a few bytes (`chrome\windows_services\elevated_tracing_service` and `chrome\updater\app\server\win`; CEF's table names .2270). The failing step prints a `copy /y <temp dir>\* …\third_party\win_build_output\midl\…` line that takes our MIDL's output. It came back on the second (fresh-checkout) build, so the script now does it itself (D155): ninja's output goes to `<dir>\code\build-8078-release.log`, and on a failure with such a line it copies and builds again, up to 4 times (the build stops at the first failure, so the two libraries cost two attempts, a few minutes each); any other failure stops the script.
- **Resuming.** The free-space check refused a resumed run, as the checkout already used the space; it now applies only to a fresh start (no `<dir>\code` yet). A rerun keeps `out\` (same Chromium version: no sync, no clean) and goes straight on with the compile.
- gclient prints "STALL DETECTED" every 5 minutes while it fetches `src`; that is not a stall while the drive keeps filling.

## Cost

| | |
|---|---|
| Disk | **Peak about 45 GB, 0.4 GB kept** (measured on the first run, above). The script refuses to start with less than 60 GB free on `<dir>`'s drive (`-MinFreeGB`). Download caches (CIPD's, under `<dir>\cache`) go as soon as the checkout is done; once the distribution is laid out, the checkout, its build, depot_tools and vpython's environments go too, leaving `<dir>\cef` (the distribution, under 1 GB) and nothing else; `-Keep` keeps them for a quicker next build. No shared git cache is used. The published figures are for heavier builds: CEF asks for 200 GB for its automated builds, which keep Chromium's history and build debug too ([Automated build setup][auto]), and 150 GB for a debug build alone ([Master build quick start][quick]); Chromium asks for at least 100 GB for a checkout and a build ([Chromium's Windows build instructions][chromium]). This one drops the history, the test data, the debug build and the debug symbols (`symbol_level=0`, which the symbol-heavy debug builds behind those figures do not), and the first run peaked at about 45 GB. `<dir>` can be on any drive, must be outside the repository, and should be a short path. |
| Memory | 16 GB at least, 32 GB better ([Master build quick start][quick]). |
| Time | About 8 hours on 16 cores (the first run, above): an hour of checkout, the rest compiling. |
| Tools | Visual Studio 2022 17.13.4 or later with "Desktop development with C++" and ATL/MFC, the Windows SDK 10.0.28000 (CEF's table for branch 8078 in [Branches and building][branches] names .2270; .1839 builds, with the MIDL step below) and Debugging Tools for Windows from any SDK, git and Python 3. |

Run it again after a failure: nothing is deleted then, and `automate-git.py` picks up the checkout and the build where they stopped. After a crash or a power loss mid-compile, first delete the build outputs written in the last minutes before it (`.obj`, `.lib`, `.dll`, `.exe`, `.rlib`, `.rmeta`, `.tmp` and `thinlto-cache` entries under `<dir>\code\chromium\src\out\Release_GN_x64`), so no half-written file is taken as done.

**`-Jobs <n>`** caps the compile at `n` parallel jobs and runs the whole build at below-normal priority (it is inherited by every compiler). `automate-git.py` has no such switch and `autoninja` reads no limit from the environment for siso, only its `-j`, which it passes on as siso's `-local_jobs`; the script adds `-j <n>` to the `autoninja` command in its downloaded `automate-git.py`. The second build's first attempt with all 16 cores busy ended in a hard crash of the machine (no blue screen) after about 2 hours of compiling; it was resumed with `-Jobs 10` and finished the compile in another 4 hours 25 minutes without trouble (about 6.5 hours of compiling in all, against 7 at full load on the first build). The default, `0`, is one job a core at normal priority.

## Stock CEF or ours

The `cef-dll-sys` build script takes CEF from `CEF_PATH`, which `.cargo/config.toml` sets to `.cef`. An environment variable wins over that, so:

```powershell
$env:CEF_PATH = '<dir>\cef'   # our build; cargo rebuilds CEF's wrapper and copies our libcef.dll
cargo build
Remove-Item Env:CEF_PATH       # back to the stock download in .cef
```

`scripts\build-sandboxed.ps1` (and so `scripts\package.ps1`) builds with whatever `CEF_PATH` names, so the shipped form takes our build with no other change. A CEF bump changes the four pins and needs a new build; until then `cef-dll-sys` refuses a CEF newer than its own.

## Licences (D24)

- **Copyright: nothing new.** Stock CEF already carries Chromium's FFmpeg (LGPL-2.1-or-later, built without its GPL parts), listed in its `CREDITS.html`. `ffmpeg_branding=Chrome` adds FFmpeg's H.264 and AAC decoders to the same library. The LGPL asks that users can get its source and rebuild it: this script and the public CEF and Chromium source are that. The build's `CREDITS.html` ships beside `libcef.dll`, as today. AGPL-3.0 and LGPL-2.1-or-later combine.
- **Patents: the owner's call (D149).** H.264, HEVC and AAC are covered by patent pools. D36 assumed Windows' own decoders would do all the decoding; that is not quite so: with `ffmpeg_branding=Chrome` FFmpeg's own H.264 and AAC decoders are in the build as the software path, beside Windows' hardware decoding (D3D11, Media Foundation). HEVC goes through Windows only, which on many PCs needs Microsoft's HEVC Video Extensions. ⚠ Both read from Chromium's FFmpeg configuration and media code, not yet from the built library: the first build confirms them (S7's page, with and without hardware decoding). The owner decided on 2026-11-28 to build with codecs and takes the licensing call; a legal review before a public release still checks it, including GPL-3's patent clause (AGPL-3.0 §11: conveying while relying on a patent licence), which the public source answers.
- **Widevine:** not in the build. Google's CDM still comes through the component updater only once the user allows it (D36), and is Google's licence, not ours.

## Acceptance

- [x] `scripts\build-engine.ps1` refuses a `-Dir` inside the repository, and a drive with less free space than `-MinFreeGB`, before downloading anything; it leaves about 1 GB in `<dir>` unless `-Keep`. (Checked on 2026-11-28.)
- [x] On a drive with 60 GB free it produces `<dir>\cef\156.0.31\cef_windows_x86_64\` and `cargo build` with `CEF_PATH` pointing there links and runs; the page reports H.264, AAC and HEVC as playable. (2026-11-29, "First run" above.)
- [x] It refuses before any download without the Windows SDK 10.0.28000 or a `dbghelp.dll` in its Debuggers folder. (A refusal checked on 2026-11-29, by an earlier form of the check that asked for dbghelp 10.0.28000; `vs_toolchain.py` asks only for the file.)
- [ ] S7's page (`cargo run -- --spike=s7` from `spikes/`, with `CEF_PATH` set) plays H.264 baseline and high, AAC and, where Windows has the decoder, HEVC; the open codecs still play, with hardware VP9 and AV1.
- [ ] Vimeo, a Twitch stream and an Instagram reel play.
- [ ] The idle network check (`tests/platform/idle-capture.ps1`) shows nothing that the stock build does not.
- [ ] The web platform pages of `tests/platform/README.md` pass (WebGPU, WebGL, WASM, WebRTC unchanged).
- [x] A patch in `patches/engine/` is applied by the build, and a rerun on a kept checkout reverts and reapplies it without a new checkout. (2026-11-30: `119 patches total (118 applied, …)` on the fresh checkout, `(1 applied, 118 skipped, 0 failed)` on each rerun.)
- [x] `tests\platform\engine-check.ps1` passes on our build, and with `-Stock` on a stock build; on the stock build without `-Stock` it fails the seven proprietary rows. (2026-11-30, 10 of 10 on the rebuilt engine.)

## The rest of M12, on top of this build

After the first release (the owner's call of 2026-11-30): none of these is needed to ship.

Each is a patch or a GN define on the same build, one pull request each, after the first build runs:

| Task | What it needs | Decisions |
|---|---|---|
| Remove Google's service endpoints at build time | GN defines where Chromium has them (Safe Browsing, for one), and a CEF patch for the rest, never removing a web platform feature (AGENTS rule 8); each checked against the idle capture. ⚠ Which defines branch 8078 accepts: read Chromium's `.gni` files at the pinned commit first. | D20 |
| Certificate revocation data as a pack | Nothing: done on stock CEF (spike S10). Chromium's CRLSet component reads the `crlset` pack's CRLSet from the profile once components register. | D37, D150 |
| Pass Chromium's DNS alias chain to Shield | A CEF patch: expose the response's DNS aliases (Chromium keeps them on the URL response, ⚠ S2) to the resource request handler, so Shield runs the lists on every name. | D33, O19 |
| Identity patches in the engine | CEF or Chromium patches for what injected script cannot reach: `navigator.platform` in workers, a shared worker from a `blob:` URL, the service worker's user agent (ROADMAP M3); then the injected overrides retire where the patch covers them. | D41, O15 |
| Build in CI | A self-hosted or large runner with the disk above; GitHub's hosted Windows runners have far less. | D149 |

Each of those pull requests rebuilds once on a kept checkout (below), runs the engine check with its own rows added, and runs the idle capture.

## Our patches (D155)

A patch is a file in `patches/engine/`, made the way CEF makes its own: `git diff --no-prefix` in `chromium\src` (paths from there, applied with `-p0`), one change a file, named for what it does. `build-engine.ps1` copies each into the checkout's `cef\patch\patches\` as `renegade-<name>.patch` and appends its entry to `cef\patch\patch.cfg` (`patches += [...]`, after CEF's own list), after the checkout and before the build. CEF's own `patcher.py` then applies them, after CEF's patches, when the build step starts (`gclient_hook.py`); a patch that does not apply stops the build there, with `patcher.py`'s error in the log. `patch.cfg` starts again from the clean CEF clone (`<dir>\code\cef`) on every run, so a renamed or deleted patch leaves no entry behind.

On a kept checkout the source still carries the last run's patches. Before copying the new ones, the script reverts every file the previous copies touched (CEF's `patch_updater.py --revert`, which checks them out again and deletes files a patch added); `patcher.py` then reapplies CEF's own patches to any of those files and ours on top. So an edited patch applies cleanly without a new checkout, and ninja recompiles only what the touched files reach.

`patches/engine/opaque-page.patch` keeps a tab's page opaque, so a page with no background of its own is white as in other browsers, not the dark theme colour behind it (D181).

`patches/engine/readme-note.patch` only adds a line to Chromium's `README.md`, which nothing compiles: it shows the mechanism applying (the build log's `Apply renegade-readme-note.patch … successfully applied`) and goes with the first real patch.

## A kept checkout (`-Keep`)

`-Keep` leaves the checkout (`<dir>\code`), its build output, depot_tools and vpython's environments in place, so the next run skips the checkout and ninja rebuilds only what changed:

| | |
|---|---|
| Disk kept | **About 42 GB** (2026-11-30): the checkout and its build 40.6 GB, depot_tools 0.8 GB, vpython's environments 0.6 GB, the distribution 0.4 GB. |
| Rerun, no change | **16 minutes** (at `-Jobs 10`): the patch reverted and reapplied, `gn gen` for CEF's four configurations (most of it), a ninja pass with nothing to do, and the distribution made and laid out again. |
| Rerun after a patch | Depends on what the patch touches: a `.cc` deep in `net/` or `blink/` relinks `libcef.dll` (the link alone takes a while); a widely included header recompiles much of Chromium. |

A rerun keeps `-Dir`'s distribution until the new one is built, then replaces it. Delete `<dir>\code` (or run once without `-Keep`) to go back to the 0.4 GB.

## The engine check

`tests\platform\engine-check.ps1` starts a build of Renegade with a fresh profile and `--remote-debugging-port`, opens a page (https://example.org/ by default), evaluates each of its rows there with DevTools' `Runtime.evaluate` and compares the answers: one `pass` or `FAIL` line a row, and the exit code is the number that failed. Its rows today are the codecs above; `-Stock` expects stock CEF's answers instead, to show the check tells the two apart. A patch's pull request adds rows for what the patch changes (an expression may return a promise) and puts the output in the pull request.

```powershell
$env:CEF_PATH = '<dir>\cef'; cargo build -p renegade-app; Remove-Item Env:CEF_PATH
powershell -ExecutionPolicy Bypass -File tests\platform\engine-check.ps1
```

[auto]: https://chromiumembedded.github.io/cef/automated_build_setup
[branches]: https://chromiumembedded.github.io/cef/branches_and_building
[quick]: https://chromiumembedded.github.io/cef/master_build_quick_start
[chromium]: https://chromium.googlesource.com/chromium/src/+/main/docs/windows_build_instructions.md
