# S1: Window and view

> Milestone M0 spike. Code: [`spikes/`](../../spikes/) (`src/lib.rs`, `src/s1.rs`). Run: `cargo run -- --spike=s1` from `spikes/`.
> Checked on Windows 11 x64, stable MSVC Rust 1.99.1, `cef` crate `156.7.0+156.0.31` (CEF 156.0.31, Chromium 156.0.8078.100), November 2026.

## Result

**Works.** A Rust executable opens a native window through CEF Views, hosts one browser view, loads pages, and renders WebGPU and WebGL on the real GPU. Two things are required that the plan did not know about: a Windows application manifest inside the executable, and (for the sandbox) a different process arrangement than "one `.exe`".

## What was tried

1. Add the `cef` crate and build an empty program, to see how the binaries arrive and what the build needs.
2. Open a top-level window with one browser view and load a URL.
3. Load a WebGPU sample, a WebGL page and `chrome://gpu`; probe each from script; save a screenshot of each.
4. Look at the process tree while it runs.
5. Build the same code with the `sandbox` feature and run it through CEF's bootstrap executable.

## How the binaries are obtained

Nothing has to be installed by hand. The `cef-dll-sys` build script (a dependency of `cef`) does it:

- With no configuration it downloads the CEF "minimal" distribution for the target into its own `OUT_DIR` (so once per profile, and again after `cargo clean`).
- With the environment variable `CEF_PATH` set, it downloads to `<CEF_PATH>/<cef version>/cef_windows_x86_64/` once and reuses it. The spike sets this in `spikes/.cargo/config.toml` to `<repo>/.cef` (already git-ignored), so `cargo run` needs no manual step.
- The download comes from `https://cef-builds.spotifycdn.com` (override: `CEF_DOWNLOAD_URL`). The archive's SHA-1 from the CEF build index is written next to it in `archive.json`.
- The README also offers `cargo run -p export-cef-dir` to pre-fetch into a shared directory. Not needed.

The build script then compiles CEF's C++ `libcef_dll_wrapper` with **CMake and Ninja** (both must be on `PATH`, plus the MSVC C++ toolchain), links `libcef`, and **copies the CEF runtime files into `target/<profile>/`** next to the executable. That copy is why `cargo run` works with no `PATH` changes on Windows.

| | |
|---|---|
| Archive | `cef_binary_156.0.31+ge603d97+chromium-156.0.8078.100_windows64_minimal.tar.bz2`, 175 MB |
| Extracted | 427 MB (runtime files plus headers and wrapper sources) |
| Tools used | CMake 4.3.3, Ninja 1.12.1, Visual Studio 2022 C++ tools |
| Crates pulled in | 158 in `Cargo.lock` (most are build-time: the downloader, CMake glue) |

## Build time

Measured once each on the development machine; treat as orders of magnitude.

| Build | Time |
|---|---|
| First debug build, including the 175 MB download, extraction and the C++ wrapper | 2 min 19 s |
| First release build (binaries already downloaded) | 1 min 22 s |
| First build with the `sandbox` feature (the wrapper is rebuilt) | 1 min 8 s |
| Rebuild after editing spike code | 3 to 7 s |

## Output size

| | Size |
|---|---|
| Spike executable, release (all four spikes) | 0.8 MB |
| Spike executable, debug | 1.9 MB |
| CEF runtime files that must ship beside it | about 406 MB |
| of which `libcef.dll` | 295 MB |
| of which `locales/` (220 files) | 51 MB |
| of which `dxcompiler.dll`, `resources.pak`, `icudtl.dat` | 26 MB, 25 MB, 11 MB |
| `target/debug` after a build | 2.3 GB |

The browser's download size is therefore set by CEF, not by our code. The updater's per-file patches ([updater.md](../specs/updater.md)) matter most for `libcef.dll`.

## How the processes are arranged

**Without the sandbox** (what `cargo run` does): one executable is every process. The browser process starts copies of itself with `--type=...`. `execute_process` returns `-1` in the browser process and the exit code in a child, so `main` begins with:

```rust
let code = execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
if code >= 0 { std::process::exit(code); }
```

Observed tree for one tab: browser, `gpu-process`, `utility` (network service), `utility` (storage service), and one `renderer` per site instance. `Settings.browser_subprocess_path` can name a separate helper executable instead; not needed on Windows and not tried.

**With the sandbox** (the `sandbox` feature of the `cef` crate, on by default): on Windows the application is no longer an executable.

- The program is built as a **DLL** (`crate-type = ["cdylib"]`) that exports `RunWinMain` or `RunConsoleMain`.
- The executable is CEF's own **`bootstrap.exe`** (GUI) or **`bootstrapc.exe`** (console), renamed to the DLL's name. It loads `<name>.dll` in every process and calls the export, passing `sandbox_info`, which the program hands to `execute_process` and `initialize`.
- Tried: `cargo build --features sandbox --lib`, copy `bootstrapc.exe` to `renegade_spikes_lib.exe`, run it. `chrome://sandbox` then reports renderers as **Lockdown, Untrusted integrity**, the GPU process as Limited / Low integrity, the storage service as Lockdown. The network service is not sandboxed (Chromium's default on Windows).
- A plain executable built with the `sandbox` feature refuses to start; the `cef-rs` example prints "requires bootstrap.exe".

This matters for M1 and M8: on Windows, `renegade.exe` will be CEF's bootstrap (or our launcher followed by it) and our code will be `renegade.dll`. Code signing has to cover both.

## Window and view

All through CEF Views; no other windowing crate.

| Need | API (Rust names in the `cef` crate) |
|---|---|
| Process start | `api_hash`, `args::Args::new`, `execute_process`, `initialize`, `run_message_loop`, `shutdown` |
| App callbacks | `wrap_app!` → `App::browser_process_handler`, `App::render_process_handler` |
| Ready to create browsers | `BrowserProcessHandler::on_context_initialized` (UI thread) |
| Browser view | `browser_view_create(client, url, settings, extra_info, request_context, delegate)` |
| Window | `window_create_top_level(delegate)`; `wrap_window_delegate!` with `on_window_created`, `can_close`, `preferred_size` |
| Layout of several views | `Window::set_to_box_layout(&BoxLayoutSettings)`, `add_child_view`, `BoxLayout::set_flex_for_view` |
| Per-browser callbacks | `wrap_client!` → `display_handler`, `life_span_handler`, `load_handler`, `request_handler`, `permission_handler` |
| Closing | `WindowDelegate::can_close` → `BrowserHost::try_close_browser`; `LifeSpanHandler::on_before_close`; `quit_message_loop` |
| Run later / on another thread | `wrap_task!` + `post_task` / `post_delayed_task(ThreadId::UI, …)` |
| Page console | `DisplayHandler::on_console_message` |
| Run script in a page | `Frame::execute_java_script` |
| Screenshot | DevTools `Page.captureScreenshot` (see S4 for the DevTools plumbing) |

The binding is complete for everything S1 to S4 needed. Its style: every CEF interface is a `wrap_…!` macro that turns a struct plus an `impl` block into a ref-counted CEF object; struct fields must be `Clone`. Handles such as `Browser`, `Frame` and `Callback` are `Send + Sync`. Strings are `CefString` (UTF-16); most getters return a `CefStringUserfree` that has to be converted.

A browser view created this way is **Chrome style** by default (`BrowserHost::runtime_style() == RuntimeStyle::CHROME`) and shows page content only: no toolbar, no tab strip.

## GPU

Probed from script in each page and read from `chrome://gpu`:

- `chrome://gpu` feature status: **WebGL: Hardware accelerated. WebGPU: Hardware accelerated.** Also Canvas, Compositing, Rasterization, Video Decode, Video Encode: hardware accelerated.
- WebGL 2 context: `ANGLE (<vendor>, <the machine's discrete GPU>, Direct3D11 vs_5_0 ps_5_0, D3D11)`. Not SwiftShader.
- WebGPU: `navigator.gpu.requestAdapter()` returns the same GPU's adapter, `isFallbackAdapter` false, 21 features, `requestDevice()` succeeds.
- The WebGPU sample (rotating cube, `webgpu.github.io/webgpu-samples`) and the WebGL page (`get.webgl.org`) both draw; confirmed in screenshots.
- `requestAnimationFrame` runs at the display's refresh rate (145 per second on the test monitor) when the window is visible.

## Surprises

1. **No manifest, no GPU.** A Rust executable has no Windows application manifest. Without one that declares Windows 10 support, Chromium sees "Windows NT 6.2" (Windows 8), the GPU process exits at start (`GPU process exited unexpectedly: exit_code=-2147483645`, three times), and everything silently falls back to software: WebGL and WebGPU **disabled**, `requestAdapter()` returns `null`. Embedding a manifest fixed it completely. The spike does it with two linker arguments from `build.rs` (`/MANIFEST:EMBED`, `/MANIFESTINPUT:`); the `cef` crate's `bundle-cef-app` tool writes a side-by-side `.exe.manifest` instead.
2. **Covered windows are throttled.** A window hidden behind another reported 1 frame per second. With `--disable-features=CalculateNativeWinOcclusion` the same page ran at 145. This is Chromium's normal behaviour, not a fault, but benchmarks and the verifier must not measure an occluded window.
3. **Chromium's own profile data appears at once.** `root_cache_path` fills with `Default/`, `Local State`, and component-updater downloads (`CertificateRevocation`, `Safe Browsing`, `OptimizationHints`, `WidevineCdm`, and about twenty more) on an ordinary run. The engine is talking to Google by default. Turning that off is already an M1 task ([ARCHITECTURE §12](../ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network)); this confirms it is needed.
4. **Extensions from the Windows registry.** In Chrome style, CEF reads `Software\Google\Chrome\Extensions` and installs what other programs registered there into every profile (see [S3](S3-personas.md)). Logged as an open question for S5.
5. **One instance per `root_cache_path`.** A second process with the same root prints "Opening in existing browser session.", `initialize` returns `0`, and the first instance gets `BrowserProcessHandler::on_already_running_app_relaunch`.
6. **A panic inside a CEF callback aborts the process** ("panic in a function that cannot unwind"), because callbacks are `extern "C"`. The no-`unwrap` rule matters twice over in `renegade-engine-cef`.
7. **CEF logs to `<root_cache_path>/chrome_debug.log` by default**, including every page's console messages. `Settings.log_severity = LogSeverity::DISABLE` turns it off; `Settings.log_file` moves it.
8. **Command-line switches pass straight through** to Chromium (`Settings.command_line_args_disabled` is off by default). The spike uses its own `--spike=…` switches without trouble; the real browser should decide which switches it accepts.

## What this means for the build

- M1 must embed a manifest, or nothing is GPU-accelerated.
- M1 must choose the sandboxed arrangement on Windows (DLL plus bootstrap executable); it changes what the launcher in [updater.md](../specs/updater.md) starts.
- CMake and Ninja become build requirements; CI needs them.
- Set `CEF_PATH` for the workspace so the 175 MB download happens once.
