# Renegade architecture

> **Status: M2 under way.** The workspace, the engine boundary (§7), the window layout and shell UI v0 with its `renegade://` bridge (§9), and Shield's layer 1 (§8, station 2) exist; the rest is design. Items marked ⚠ are assumptions that a spike in [ROADMAP.md](ROADMAP.md) milestone M0 must confirm before code is built on them. When a spike settles one, update this file and [DECISIONS.md](DECISIONS.md) in the same change.
>
> All eight M0 spikes are done. What they confirmed is stated here as fact with a link to the findings in [spikes/](spikes/); what they refuted has been corrected; what they left open is a numbered question in [DECISIONS.md](DECISIONS.md). No ⚠ is left in this file.

## 1. In one paragraph

Renegade is a Rust application that embeds Chromium (through CEF) to draw web pages, and replaces everything around the renderer: the window, the tabs, the address bar, the network policy, storage isolation, the AI, the updater. Chromium renders. Rust decides what Chromium may load, what a page may learn about the user, and what the user sees.

## 2. The engine decision

"Forget everything we know about browsers" applies to the experience, not to the HTML renderer. The feature list fixes the engine for us:

| Requirement | Consequence |
|---|---|
| YouTube, banking, every real site works | Needs a top-tier engine: Chromium, Gecko or WebKit |
| WebGPU, WebGL, Three.js, WASM threads | Chromium has the most complete implementation |
| Standard Chrome extensions | Needs Chromium's extension system |
| Rewrite network responses, isolate storage per tab, spoof device APIs | Needs deep embedding hooks, not a system webview |
| Rust | The embedder must be Rust; the engine does not have to be |

Options considered:

| Option | Web compat | Chrome extensions | Hooks we need | Rust | Verdict |
|---|---|---|---|---|---|
| **CEF (Chromium Embedded Framework) via the `cef` crate** | Full | Most: they run without Chrome's UI; popups and tab APIs have limits (S5, O16) | All but editing response headers (O12) | Embedder is 100% Rust | **Chosen for desktop** (go, end of M0: D2) |
| Fork Chromium (the Brave model) | Full | Full | All, by patching C++ | Mostly C++ | Fallback if CEF blocks us (see D2) |
| Servo | Not yet: many sites break, no extension API | None | Good, native Rust | Pure Rust | Experimental second engine, later |
| System webviews (WebView2 / WKWebView / WebKitGTK via `wry`) | Differs per OS | Windows only, partial | Weak on macOS and Linux | Yes | Rejected: three different browsers |
| New engine from scratch | None for years | None | n/a | Yes | Rejected: hundreds of engineer-years |

So: **all code we write is Rust** (plus HTML/CSS/JS for the shell UI and the scripts injected into pages). The renderer is Chromium, consumed as a prebuilt CEF binary through the [`cef` crate](https://crates.io/crates/cef) (tauri-apps/cef-rs; version `156.7.0+156.0.31` at the time of writing; Windows, macOS, Linux on x64 and ARM64).

The engine sits behind one trait (section 7). That is not decoration: tests need a fake engine, and mobile needs a different one (CEF does not run on Android or iOS).

## 3. Web platform guarantee

Renegade must run everything Chrome runs: WebGPU, WebGL 1/2, Three.js, Babylon.js, Unity and Unreal web builds, WebAssembly (including threads and SIMD), WebCodecs, WebAudio, WebRTC, WebXR, OffscreenCanvas, SharedArrayBuffer.

Rules that keep it that way:

1. **GPU acceleration is always on.** No feature may disable the GPU process, hardware compositing or any web API to gain privacy.
2. **Privacy features lie about identifiers, never about capability.** The identity layer may change what `adapter.info` or `UNMASKED_RENDERER_WEBGL` report. It may not remove features, clamp limits below what the content needs, or add per-frame overhead to draw calls.
3. **Truth mode** (see [specs/personas.md](specs/personas.md)) gives a site the real hardware values, for benchmarks and "can my PC run this" tools.
4. A **platform conformance checklist** runs before each release: Three.js examples, the WebGPU samples, a WebGL report page, Shadertoy, a Unity WebGL build, a WASM-threads demo. It lives in [tests/platform/](../tests/platform/README.md), with the idle network check, and runs on the sandboxed build.

Known gap, measured in [S7](spikes/S7-media.md): the stock CEF build plays VP8, VP9, AV1, Opus, Vorbis, MP3, FLAC and WAV (VP9 and AV1 with hardware decoding), and **no H.264, HEVC or AAC**. YouTube plays (it picks AV1 or VP9); Vimeo and Twitch do not. Widevine is not in the build; Chromium's component updater can fetch it from Google, after which DRM works with the open codecs only. Fixing the codecs means building CEF ourselves (milestone M12, D36, D149: [engine-build.md](specs/engine-build.md)). Until then the README must list it as a known limitation.

Packaging matters too, measured in [S6](spikes/S6-shell-ui.md#the-program-folders-permissions-m1-follow-up): WebXR's device service runs in an AppContainer, which can start only if the program's folder grants read and execute to Chromium's `chromeInstallFiles` and `lpacChromeInstallFiles` capabilities, as Chrome's installer does. Without that, immersive WebXR sessions cannot work. `scripts/build-sandboxed.ps1` sets it on its output; the installer must set it on the install folder (M8).

## 4. Processes and threads

CEF uses Chromium's multi-process model. Renegade code runs in two kinds of process:

| Process | Our code there | Notes |
|---|---|---|
| **Browser process** (one) | Almost everything: UI logic, Shield, personas, storage, AI client, updater | UI thread for window and tab state; IO thread for request callbacks (must not block: no disk, no network, no locks held across awaits) |
| **Renderer processes** (one per site instance) | A thin hook that installs document-start scripts | Sandboxed. Keep logic out of here; send data in, not code paths |
| GPU, network, utility processes | None | Chromium's own |

Long work (AI calls, list compilation, patch application, SQLite writes) runs on a Tokio runtime owned by the browser process, never on the CEF UI or IO threads. Results come back by posting a task to the UI thread.

Confirmed by the spikes ([S1](spikes/S1-window-and-view.md), [S2](spikes/S2-network-control.md), [S4](spikes/S4-injection-and-overrides.md)):

- Every process is the same program, started again with `--type=…`. On Windows, running with the sandbox means that program is a **DLL** and the executable is CEF's `bootstrap.exe` renamed to match; without the sandbox it is an ordinary executable. Renegade builds both (D21): `cargo run` gives the plain `renegade.exe` for development; `scripts/build-sandboxed.ps1` gives `renegade.dll` (from `crates/renegade-sandboxed`) with CEF's bootstrap as `renegade.exe`, which is what ships. Sandboxed, renderers run at Lockdown with Untrusted integrity and the GPU process at Low integrity; the network service is not sandboxed (Chromium's default on Windows).
- The executable needs a Windows application manifest that declares Windows 10 support. Without it the GPU process dies at start and everything silently renders in software.
- Request callbacks run on the IO thread and may give their verdict later, from any thread. Navigation, DevTools and resolver callbacks run on the UI thread.
- The renderer hook receives its script when the view is created and runs it as each frame's script context appears.
- A Rust panic inside any engine callback aborts the process.
- Extensions are Chromium's own extension system: loaded at start with `--load-extension`, limited to Renegade's own with `--disable-extensions-except` ([S5](spikes/S5-extensions.md)). Adding one means restarting the engine.
- Tab content views are Chrome style browsers in **native child windows** of the shell window; the shell and its views are CEF Views ([S6](spikes/S6-shell-ui.md), D16). There can be several such windows, each with its own shell; a tab moves between them by reparenting its native window, without reloading ([S9](spikes/S9-windows.md), D140).

## 5. System diagram

```
┌──────────────────────────────── renegade (browser process, Rust) ─────────────────────────────────┐
│                                                                                                 │
│  renegade-app ── window, tabs, commands, wiring                                                   │
│      │                                                                                          │
│      ├── renegade-shield ─── lists · network verdicts · cosmetic · scriptlets · verifier          │
│      ├── renegade-recipes ── per-site fixes (declarative), forge + reforge                        │
│      ├── renegade-personas ─ jars · fake identities · fingerprint profiles                        │
│      ├── renegade-nav ────── history · omnibox ranking · tab tree · shelf · sessions              │
│      ├── renegade-vault ──── passwords and saved info                                             │
│      ├── renegade-ai ─────── providers · detection · hardware probe · job queue                   │
│      ├── renegade-updater ── manifests · delta patches · staged swap · packs                      │
│      └── renegade-store ──── SQLite, settings, migrations                                         │
│                 ▲                                                                               │
│                 │ Engine trait (renegade-engine)                                                  │
│                 ▼                                                                               │
│  renegade-engine-cef ── the only crate that touches CEF                                           │
└───────────────┬─────────────────────────────────────────────────────────────────────────────────┘
                │ CEF C API
     ┌──────────┴───────────┬──────────────────────┬─────────────────────┐
     │ shell UI views       │ tab content views    │ renderer hook       │
     │ renegade://shell/…     │ one per tab          │ document-start      │
     │ (HTML/CSS/JS)        │ (the web)            │ scripts             │
     └──────────────────────┴──────────────────────┴─────────────────────┘
```

## 6. Workspace layout

A Cargo workspace. **Create a crate when its milestone starts, not before.**

```
crates/
  renegade-app/          binary `renegade`: wiring, window, lifecycle. Depends on everything.
  renegade-engine/       Engine trait + plain data types. No CEF. Includes FakeEngine for tests.
  renegade-engine-cef/   CEF implementation. The only place `cef` and FFI `unsafe` may appear.
  renegade-store/        SQLite access, settings, schema migrations.
  renegade-shield/       Blocking pipeline: ads, trackers, cookie banners, sponsored content.
  renegade-recipes/      Recipe format: parse, validate, store, compile to engine actions.
  renegade-personas/     Personas: storage jars, fictional identities, fingerprint profiles.
  renegade-nav/          History, omnibox ranking, tab tree, shelf, sessions, tab triage.
  renegade-vault/        Encrypted passwords and saved info.
  renegade-ai/           AI providers, local detection, hardware probe, job queue.
  renegade-updater/      Update manifests, delta patching, verification, packs.
  renegade-launcher/     The launcher: starts the version in use, marks it healthy, rolls back.
  renegade-installer/    The installer's window (WebView2), in front of the Inno setup it carries (D170).
  renegade-ffi/          The feature crates for the mobile apps, through UniFFI (Kotlin, later Swift). No engine.
android/               The Android app: Gradle, GeckoView, Kotlin, Shield's built-in extension (docs/specs/android.md).
ui/                    Shell UI: plain ES modules, Web Components, CSS. No build step (D3).
inject/                Scripts injected into pages (identity, scriptlets glue, content agents).
packs/                 Seed copies of data packs for development and first run.
tools/release/         (planned here; built as `renegade-updater`'s `release` binary, D73) Builds manifests and patches, signs them.
packaging/             Installers, icons, public signing certificate.
scripts/               Developer scripts (version bump, signing keys).
tests/fixtures/        Recorded pages and request logs for offline tests.
docs/                  This documentation.
```

Dependency rules:

- Only `renegade-engine-cef` and `renegade-app` depend on `cef`.
- Feature crates (`shield`, `recipes`, `personas`, `nav`, `vault`, `ai`, `updater`) depend on `renegade-engine` types and `renegade-store`, never on each other's internals. Cross-feature wiring happens in `renegade-app`.
- A feature crate must be testable with `cargo test -p <crate>` on a machine with no CEF binaries.
- `renegade-ffi` depends on the feature crates and on no engine; the mobile app holds the engine (GeckoView on Android, D151) and calls it. Its only `unsafe` is what UniFFI generates.

## 7. The engine boundary

Not a fixed contract: add a method only when a feature needs it. What exists today is in `crates/renegade-engine/src/lib.rs` (M1):

```rust
/// Commands the app sends to the engine, on the engine's UI thread.
pub trait Engine {
    fn open_window(&self, shell_url: &str, bounds: Option<WindowBounds>) -> ViewId;  // a window, where it was last time;
                                                            // its shell's view names it (D140, D142)
    fn create_view(&self, opts: ViewOptions) -> ViewId;     // a tab: url, its persona (the jar it uses, made with the
                                                            // persona's first tab; in memory for a burner, dropped
                                                            // with its last tab), what it carries for the persona's identity
                                                            // (its identity key and constant answers: the engine works out
                                                            // layer 1's overrides and the workers' script from it with the
                                                            // app's `set_overrides`, the renderer the identity script with
                                                            // the page script), bounds (DIP, relative to the shell), visible,
                                                            // the data the page agent starts with in its frames, and the
                                                            // rules the app's page script works from (scriptlets, D28),
                                                            // the window it goes in
    fn close_view(&self, view: ViewId);                     // ViewClosed follows unless beforeunload cancels
    fn move_view(&self, view: ViewId, window: ViewId);      // a tab to another window as it is, no reload (S9)
    fn activate_window(&self, window: ViewId);
    fn window_at(&self, x: i32, y: i32) -> Option<ViewId>; // our window on top at a screen point, DIP (D143)
    fn set_bounds(&self, view: ViewId, rect: Rect);
    fn set_visible(&self, view: ViewId, visible: bool);
    fn focus(&self, view: ViewId);                          // a shell or a tab; in a window behind, once it is active
    fn navigate(&self, view: ViewId, url: &str);
    fn nav(&self, view: ViewId, nav: Nav);                  // back, forward, reload, stop
    fn run_script(&self, view: ViewId, js: &str);           // events into the shell page (§9)
    fn page_command(&self, view: ViewId, command: PageCommand);  // find, print, zoom: the engine's own UI in the tab
    fn set_fullscreen(&self, window: ViewId, fullscreen: bool);
    fn exit_page_fullscreen(&self, view: ViewId);
    fn download_action(&self, id: u32, action: DownloadAction);  // open, show in folder, cancel
    fn set_secure_dns(&self, on: bool);
    fn set_page_state(&self, state: &str);                  // what the page script must know in every frame at once
                                                            // (where Shield is paused): to every frame, and to new tabs
    fn set_cookies(&self, persona: &str, cookies: Vec<Cookie>);  // imported sign-ins into a persona's jar,
                                                            // opened if no tab has (D156)
    fn fetch(&self, url: &str) -> u64;                      // a download for the app itself (§12); Fetched follows
    fn fetch_to_file(&self, url: &str, path: &Path) -> u64; // the same, into a file (the AI's installer); FetchProgress, then FetchedToFile
    fn requester(&self) -> Requester;                       // the app's own requests with a method, headers and body, from another thread, blocking (cloud AI, §12)
    fn waker(&self) -> Waker;                               // wakes the app on the UI thread from another thread (Woken follows): the AI queue's answers
    fn page_source(&self, view: ViewId) -> u64;             // the main frame's live DOM as HTML; PageSource follows
    fn devtools(&self, view: ViewId, method: &str, params: &str) -> u64;  // a DevTools command to the tab's page
                                                            // (its persona); DevTools follows with the answer
    fn create_popup(&self, window: ViewId, url: &str) -> ViewId;  // a list over a window's tabs (the address bar's): an owned window
                                                            // that never takes the keyboard, with a shell page; placed
                                                            // and shown with set_bounds and set_visible
}

/// Callbacks the engine makes into the app, on its UI thread, never from inside an Engine method.
pub trait EngineDelegate: Send + Sync {
    fn on_key(&self, view: ViewId, key: Key) -> bool;       // true: an app shortcut, the page never sees it
    fn on_page_request(&self, request: PageRequest) -> PageResponse;  // renegade:// (§9)
    fn on_event(&self, event: EngineEvent);                 // Ready, OpenRequested, PeekRequested, FocusLeaving, ViewClosed (alone or with the
                                                            // last window), WindowChanged, WindowClosed, TitleChanged, AddressChanged,
                                                            // LoadingChanged, FocusChanged, ZoomChanged,
                                                            // FullscreenChanged, Download, PageStarted, Requests,
                                                            // BodyFiltered, Loaded, Fetched, PageSource
    fn on_request(&self, request: &Request) -> Verdict;     // station 2, on the IO thread: allow, block, a stand-in, or sent with
                                                            // changes (a cleaner address, a trimmed referrer, Sec-GPC, cookies or
                                                            // not, measured: its answer's size comes back as Loaded); a tab's
                                                            // requests come back with their verdicts as Requests;
                                                            // also asked about a link being copied
    fn on_agent_message(&self, view: ViewId, frame: &Frame, message: &str) -> Option<String>;
                                                            // station 6: a message from the page agent, the script given at
                                                            // start that runs in every http(s) frame of a tab before the
                                                            // page's; the answer goes back to it
    fn on_response_body(&self, request: &Request, body: &[u8]) -> Option<Filtered>;
                                                            // station 5, on the IO thread: a whole response the
                                                            // verdict asked to filter; what changed comes back as
                                                            // BodyFiltered
}
```

Still to come, as their features need them (the original sketch):

```rust
// Engine
fn run_script(&self, view: ViewId, world: World, js: &str);                     // the isolated world, for Shield
/// Chrome DevTools Protocol, for emulation overrides, storage clearing, target control.
fn cdp(&self, view: ViewId, method: &str, params: serde_json::Value) -> CdpFuture;

// EngineDelegate
fn on_navigation(&self, nav: &Navigation) -> NavVerdict;          // allow, cancel, redirect
// on_request exists (allow, block, a local stand-in); a redirect to another URL and header edits
// join its verdict with their features.
fn on_cookie(&self, req: &Request, cookie: &Cookie, dir: CookieDirection) -> bool; // may send / may store
// No on_response_headers: the engine cannot edit headers of a network response (S2, O12).
fn body_filter(&self, req: &Request) -> Option<Box<dyn BodyFilter>>; // streaming rewrite
// Document start: the page agent (one script, given at start, with per-tab data in ViewOptions)
// is it so far; identity's script (M3) joins it the same way, through the renderer hook (S4).
```

`FakeEngine` (same crate) records every call and replays scripted events, so `renegade-app` logic is tested without CEF.

CEF mapping. ✔ rows were confirmed by the spike named; ✘ rows were refuted, with what to do instead.

| Need | CEF mechanism | Checked |
|---|---|---|
| Block, redirect, edit a request | `RequestContextHandler::resource_request_handler` → `ResourceRequestHandler::on_before_resource_load` (verdict now or later), `resource_handler` (local stand-in), `Request::set_url` (redirect) | ✔ [S2](spikes/S2-network-control.md); blocking built in M2 (`network.rs`): a handler only for a blocked request, which returns `CANCEL`, or one answered with a stand-in: `on_before_resource_load` returns `CONTINUE` (written out: the binding's default is `CANCEL`) and `resource_handler` serves it with status 200. Every request of a tab is reported back with its verdict, in batches |
| Tracking protection | Preferences of the tabs' context (`profile.cookie_controls_mode` 1, `enable_do_not_track`, `enable_a_ping` off) and features off (Protected Audience, Attribution Reporting); per request, station 2's `Rewrite`: `Request::set_url`, `set_referrer`, `set_header_by_name`, and a `CookieAccessFilter`. **A request with a handler gets its cookies from CEF, which ignores Chromium's third-party cookie setting**: the filter decides for those. `RequestContext::set_content_setting` cannot make a third-party cookie exception for a top-level site (it needs a requesting URL). The `privacy_sandbox.m1.*` preferences are ignored | ✔ M2, [S2 "Found in M2"](spikes/S2-network-control.md#found-in-m2-tracking-protection) |
| The app's own downloads | `urlrequest_create` on the global context (the shell's), from a posted task, flags 0 (no cookies or credentials); kept until `on_request_complete`. No tab, so station 2 never sees it | ✔ M2 |
| A new page in a tab | `LoadHandler::on_load_start` for the main frame: a committed document, never a same-page navigation | ✔ M2 |
| A page's HTML | `Frame::source` with a `StringVisitor`: the renderer serializes the frame's live DOM (scripts' changes included), and the visitor is called on the UI thread. The main frame only: a frame's own document is not in it | ✔ M2 |
| Rewrite a response body | `ResourceRequestHandler::resource_response_filter` → `ResponseFilter`, buffered or streaming, on decoded bytes | ✔ S2 |
| Edit response headers | **Not possible** for a network response. Cookies: `CookieAccessFilter`. A content security policy: a `<meta>` tag through the body filter. Anything else: a `ResourceHandler` that fetches and replays the response (O12) | ✘ S2 |
| Cookie policy | `CookieAccessFilter::can_send_cookie`, `can_save_cookie` | ✔ S2 |
| Top-level navigation control | `RequestHandler::on_before_browse` | ✔ S2 |
| Resolve a host name | `RequestContext::resolve_host` | ✔ S2 |
| Storage isolation per persona | one `RequestContext` per persona; its `cache_path` a **direct child** of `root_cache_path`; create views only after `on_request_context_initialized` | ✔ [S3](spikes/S3-personas.md); built in M3: a persona's context is made with its first tab, which waits for it with any others; half a minute after, the engine logs an error if the persona's directory is still empty (rule 1) |
| Script before any page script, in frames | renderer `RenderProcessHandler::on_context_created` + `V8Context::eval`; the script travels in `extra_info`. CDP `Page.addScriptToEvaluateOnNewDocument` also works, with more conditions | ✔ [S4](spikes/S4-injection-and-overrides.md); the page agent built on it in M2 (`agent.rs`) |
| A page script talking to the app | renderer: a native function (`v8_value_create_function` with a `V8Handler`) passed to the script, which sends `Frame::send_process_message(BROWSER)`; browser: `Client::on_process_message_received` on the UI thread, answered with `Frame::send_process_message(RENDERER)` to `RenderProcessHandler::on_process_message_received`, which calls the script back with `execute_function_with_context`. A round trip takes 50 to 500 ms while a busy page loads: what must apply before the first paint travels in `extra_info`. A library the agent loads by name (`load`: autoconsent) travels there too, kept once per renderer process, and is run by `V8Context::eval` from the renderer hook, which a page's content security policy does not govern | ✔ M2, [S4 "Found in M2"](spikes/S4-injection-and-overrides.md#found-in-m2-the-page-agent) |
| Script before any worker script | CDP auto-attach with pause (`Target.setAutoAttach`, `Runtime.evaluate`) **and** a body filter that prepends to worker scripts; each misses some worker kinds, together they cover all but one corner (a shared worker from a `blob:` URL); module workers too | ✔ S4; both used (D41), about 0 to 20 ms a paused worker on an idle page |
| Device/locale/geo overrides | CDP `Emulation.*` through `BrowserHost::send_dev_tools_message` or `execute_dev_tools_method`, sent again to every child target | ✔ S4; what stays real in workers: D41. Built in M3 (`identity.rs`, D45): one session per tab, set up before its first page loads (tabs are made blank); the page's overrides sent from `on_before_browse`, a child target's as it is held at start, then let go. Languages are the request context's `accept_language_list`, not an override |
| Permission prompts | `PermissionHandler::on_show_permission_prompt` | ✔ S4 |
| Window, layout | CEF Views: `Window`, `BrowserView`, box layout. A window holds **at most one** Chrome style browser view, ever, so tabs are native child windows (D16) | ✔ [S1](spikes/S1-window-and-view.md), S3 |
| Shell UI pages | custom scheme `renegade://` (`STANDARD`, `SECURE`, `CORS_ENABLED`, `FETCH_ENABLED`, `DISPLAY_ISOLATED`) through a `SchemeHandlerFactory` registered on the shell's own context only | ✔ [S6](spikes/S6-shell-ui.md) |
| Tab content views | Chrome style browsers as native child windows (`WindowInfo::set_as_child`, `browser_host_create_browser`), shown and hidden with `SetWindowPos` (`BrowserHost::was_hidden` does nothing for Chrome style); a tab never shown is hidden with DevTools `Page.setWebLifecycleState` | ✔ S6 |
| Overlays | Above the shell: `Window::add_overlay_view`. Above a tab: only an owned frameless window (`WindowDelegate::is_frameless`, `parent_window`). Built in M4 as a native popup instead (`WindowInfo` with `WS_POPUP`, `WS_EX_NOACTIVATE`, the shell's window as owner), since a Views window cannot be shown without activation: the address bar's list | ✔ S6, M4 ([S6, Found in M4](spikes/S6-shell-ui.md#found-in-m4-the-address-bars-list-window)) |
| Extensions | `--load-extension=<folders>` and `--disable-extensions-except=<same>`; windows Chrome opens by itself arrive through `BrowserProcessHandler::default_client` | ✔ [S5](spikes/S5-extensions.md) |
| Clear one origin's storage or cookies; sizes | CDP `Storage.clearDataForOrigin`, `Storage.getUsageAndQuota`; a site's cookies, its parent domain's included: `Storage.getCookies`, then `Network.deleteCookies` for each. Sent as raw messages (`BrowserHost::send_dev_tools_message`) with an observer per tab (`devtools.rs`) | ✔ [S8](spikes/S8-site-data.md), M4 |
| Clear the HTTP cache | `RequestContext::clear_http_cache`: the whole persona only, not one site | ✔ S8 |
| Downloads | `DownloadHandler`: `can_download` (write it out: the C++ default is true), `on_before_download` chooses the path, `on_download_updated` reports and cancels. Chrome keeps the mark of the web. `renegade://` downloads only with `Content-Disposition: attachment` | ✔ M1 |
| Find, print, zoom | Chrome's own find bar (`execute_chrome_command(IDC_FIND)`), print preview (`BrowserHost::print`) and zoom (`BrowserHost::zoom`, per site); no zoom callback, so the engine polls `zoom_level` | ✔ M1 |
| Context menu | `ContextMenuHandler::on_before_context_menu` removes what is not an in-tab command; `CommandHandler::on_chrome_command` turns view-source into a tab | ✔ M1 |
| Full screen | `DisplayHandler::on_fullscreen_mode_change` (Chrome style resizes the tab's own window: place it again), `Window::set_fullscreen`, `BrowserHost::exit_fullscreen` | ✔ M1 |
| DevTools | `LifeSpanHandler::on_before_dev_tools_popup`: give it a client of its own, or it takes the tab's | ✔ M1 |

## 8. The request pipeline

Every load passes these stations in order. Each station's owner is in brackets.

```
1 navigation      nudge check → strip tracking params → unwrap tracking redirects → HTTPS upgrade   [app, shield]
2 request         integrity allowlist → site recipe rules → filter engine → host and IP lists →
                  CNAME uncloak → verdict: allow | block | redirect to surrogate | rewrite          [shield]
3 request headers trim Referer, add Sec-GPC, drop third-party cookies, normalise UA and languages   [shield, personas]
4 response head   refuse third-party cookies (cookie filter); headers themselves cannot be edited  [shield]
5 response body   JSON prune / HTML filter / CSP as a <meta> tag, only for URLs a rule names        [shield, recipes]
6 document start  identity script → scriptlets → cosmetic CSS (main world, before page scripts)
                  content agents (isolated world): procedural hiding, cookie banners,
                  player guards, verifier probes                                                    [personas, shield, recipes]
7 after load      verifier checks page health against the action ledger → relax or escalate         [shield]
```

Two rules hold the whole thing together:

- **The ledger.** Every action a station takes on a page is recorded (rule id, layer, target, outcome). The Shield panel shows it to the user; the verifier uses it to find what broke a page.
- **The ladder.** Every blocking action has milder variants: `block → redirect to a harmless stand-in → let it load but hide what it draws → allow`. When a page breaks, the verifier steps the culprit down the ladder instead of giving up, and never steps down to "show the ad" while a milder block still works.

What spikes S2 and S4 fixed about the pipeline:

- **Stations 2 to 5 hang on the persona's request context**, not on the tab. Requests made by shared workers and service workers never reach a tab's handler and arrive with no tab attached; the ledger has to cope with that. The service worker's own script file reaches no handler at all, though everything it then requests does.
- **Only requests that need action get a handler.** Asking costs about 2 µs; attaching a handler adds about 0.2 ms to that request whatever it does. Station 3's header changes should therefore come from engine settings where a setting exists.
- **`Accept-Language` is not a per-request header.** It is set per request context or by the DevTools override.

Details: [specs/shield.md](specs/shield.md), measurements in [spikes/S2-network-control.md](spikes/S2-network-control.md).

## 9. Shell UI and the bridge

The browser's own UI (tab sidebar, address bar, panels, settings, first run) is web content served from the custom scheme `renegade://shell/…`, rendered by CEF in privileged views. No second UI toolkit, and the UI can be restyled by anyone who knows CSS.

- **UI → Rust:** `fetch("rpc/<command>", { method: "POST", body: json })` from `renegade://shell/`, so `renegade://shell/rpc/<command>`: same origin, no CORS (S6 tried both this and a separate `renegade://rpc` host). The engine hands the request to the app on the UI thread (`EngineDelegate::on_page_request`) and answers when the app has. One mechanism, no V8 bindings. On load the shell asks `rpc/ready` for the whole state, so nothing it missed while loading matters.
- **Rust → UI:** the app calls `run_script` on the shell frame with `renegade.dispatch(event)`; the event is JSON, which also escapes whatever a page title holds.
- **Privilege:** only the shell may reach `renegade://shell` and its RPC, enforced three times ([S6](spikes/S6-shell-ui.md)): the scheme is registered `DISPLAY_ISOLATED`, so the engine refuses web pages' loads, frames, fetches and navigations to it; the handler for every host is registered on the shell's own request context, and a persona's context gets handlers only for the **public hosts** a tab may show (`renegade://newtab`, `renegade://test`), each registered by domain; and on the shell's context the handler serves only the shell's browser and the address bar's list, and only a frame showing a `renegade://shell/` page (or none yet, on the first load). Neither browser ever leaves the shell's pages: `on_before_browse` refuses every other navigation, a dropped link or a script's included. It does **not** use the `Origin` header: the shell's own requests carry `Origin: null`. Every `renegade://` response carries `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'`, so its pages hold no inline script or style. Measured in S6: an rpc round trip costs about 0.7 ms, an event pushed with `run_script` arrives within 1 ms. The probe on `renegade://test/` checks the first layer by hand.
- **Settings** (D18): `renegade://settings` and `renegade://welcome` are public hosts too, shown in ordinary tabs, but their RPC (`rpc/get`, `rpc/setSearchEngine`) answers only a request whose frame is the top frame of a tab showing that same page. The engine reports the frame's committed URL (`PageRequest::frame_url`), which a page cannot forge. Web pages are already stopped by the isolated scheme; this rule keeps out Renegade's other pages as well, for example a form on `renegade://test` posting to the settings RPC, which a `default-src 'self'` policy does not block.
- **Layout** (settled in S6, D16): the window is a CEF Views window; the shell is an Alloy style view filling it, on the shell's context. **Tabs are Chrome style browsers in native child windows** of that window, one per tab, on the tab's persona context, placed at the rectangle the UI reports (`rpc/layout`, from the size of its page area) and shown or hidden as the user switches. Several Chrome style *views* cannot share a Views window (one per window, ever), which is why tabs are not views. Dropdowns that must cover page content (the address bar list, extension popups) are **owned frameless windows** (the address bar's list, built in M4: a native popup owned by the window, never activated, showing `renegade://shell/list.html`, `Engine::create_popup`; the persona switcher is a pane in the sidebar for now, like the Shield panel); a Views overlay is drawn inside the window's own surface and cannot cover a native tab window. Placing a native tab window takes the UI's rectangle in DIP, relative to the shell, which fills the window's client area, and multiplies it by the scale of the window's display (`Window::display`, `Display::device_scale_factor`). Not through screen coordinates: `View::convert_point_to_screen` leaves out the window frame, so `display_convert_screen_rect_to_pixels` is fed the wrong point (found in M1, [S6](spikes/S6-shell-ui.md)). Keyboard focus between the shell and the tab windows needs the engine's help, also described in S6.

Shell pages: `renegade://shell/` (main chrome, from `ui/`), `renegade://settings`, `renegade://welcome` (first run). Public pages a tab may show: `renegade://newtab/` (a new tab), `renegade://settings/`, `renegade://welcome/` (first run, shown once), `renegade://reforge/` (a page Reforge rebuilt, layer 5: no script, by its own CSP, D96) and `renegade://test/` (fields and links for hand checks, and the isolation probes).

## 10. Storage layout

Per-user data directory: `%LOCALAPPDATA%\Renegade` (Windows), `~/Library/Application Support/Renegade` (macOS), `$XDG_DATA_HOME/renegade` (Linux).

```
profile/
  renegade.db          SQLite: settings, history, tabs, shelf, sessions, personas, recipes, site prefs, ledger stats
  vault.db           SQLite: encrypted vault records (separate file so it can be backed up or excluded alone)
  engine/            Chromium's own root directory (`root_cache_path`): its installation-level files, and
    <persona id>/    one Chromium profile directory per persona: cookies, localStorage, IndexedDB, cache, service workers
  lists/             Downloaded filter lists (<id>.txt) and the compiled engine cache (engine.dat, engine.lists)
  reports/           Page reports from the Report button (<time>-<site>/report.json, page.html). Local only, never uploaded
  packs/             Installed data packs, each with its signed manifest
  extensions/<id>/   Unpacked Chrome extensions
  logs/              Local only. Never uploaded. renegade.log (and renegade.1.log), engine.log at debug
  backups/           Copies of renegade.db made at each start (renegade-<seconds>.db), the newest 3 kept (D163)
```

`logs/renegade.log` is Renegade's own log, at the level `RENEGADE_LOG` asks for (error, warn, info, debug, trace; info by default). Below debug it records no browsing: messages carry no page titles, and any URL is cut to its scheme (`https://…`). **At debug and trace it may hold URLs, titles and file names,** and Chromium's own log is written too, as `logs/engine.log`, page console output included. Each line goes to disk as it is written, so the lines before a crash are kept; a panic is logged. Past 1 MB the file becomes `renegade.1.log`: two files at most.

Persona directories must be **direct children** of the engine's root directory. One level deeper and the engine silently keeps that persona in memory ([S3](spikes/S3-personas.md)). None may be called `Default`, in any letter case: that is Chromium's own profile for the shell's context, and a second profile on the same folder fails with a Chromium error dialog. Since M3 each tab uses its persona's directory, `engine/<persona id>/`; the first persona's id is `tabs`, the directory every tab shared before. Each is a full Chromium profile, about 5 MB when new. Chromium would write its own `History` database there, recording every visit ([S8](spikes/S8-site-data.md)); every persona's context switches that off (`history.saving_disabled`, D50), so Renegade's own history is the only one.

The program directory holds versioned copies of the app for the updater: see [specs/updater.md](specs/updater.md).

SQLite through `rusqlite` with the bundled library. One writer thread per database; migrations are numbered SQL files run at startup, each in its own transaction, the last one remembered in `user_version` (a database from a newer Renegade is refused, not touched). WAL mode, every change one transaction: a crash or a killed process loses nothing committed. Since M1 `renegade.db` holds the settings, the window's bounds and the open tabs (`crates/renegade-store`), and since M4 the history (`renegade-nav`: destinations, pages and visits, each visit written once it ends, kept 90 days by default); the tabs are saved at most half a second after they change, on the writer thread, and the closes a window close causes are not saved, so the tabs come back. A save that empties the session keeps the one it replaced, which the next start opens, and each start first copies the whole database into `backups/` (`VACUUM INTO`, the newest 3 kept; `vault.db` is not copied) (D163).

## 11. Packs: data over code

Anything that changes faster than the binary, or is specific to one website, ships as a **pack**: a signed, versioned bundle of data that the app downloads and hot-reloads without a restart.

| Pack | Content | Typical update |
|---|---|---|
| `lists` | Index of filter lists and host lists to fetch, with mirrors | weekly |
| `shield-core` | Scriptlets, surrogates, anti-adblock defusers, generic heuristics tables, SponsorBlock's endpoint and categories | weekly |
| `sites` | Built-in recipes for specific sites: YouTube first | as needed, same day |
| `consent` | Cookie-banner rules (autoconsent format), autoconsent's runtime, and keyword tables | weekly |
| `identity` | Character and place pools, fingerprint buckets, truth-mode presets | rarely |
| `models` | AI model catalog: which model for which hardware tier | monthly |
| `nudges` | Make-internet-free-again targets (D152) | rarely |
| `translate` | The languages the page translator names and offers: code, the detector's code, names; the on-device translator's engine and models (addresses, sizes, hashes) and its glue (D177) | rarely; the models when Mozilla's change (`scripts/translate-models.py`) |
| `search` | Search engines for the address bar: name and URL template. The default is DuckDuckGo (D35) | rarely |
| `destinations` | URL grouping patterns for the omnibox | rarely |
| `crlset` | Certificate revocation data: Google's CRLSet, which the app writes where Chromium's CRLSet component reads it at start (D150) | daily |

As built (M2): `shield-core`, `sites`, `consent`, `lists`, `search` and `destinations` go through the packs channel (`identity` is read by no app code yet), their seed copies in `packs/`, the packs themselves in the packs repository (`Circuit-Biscuit/renegade-packs`, [updater.md](specs/updater.md#packs)).

Rule for contributors: **if a fix names a website, it belongs in a pack, not in Rust.**

## 12. What Renegade itself sends over the network

A privacy browser has to be able to list its own connections. This table is the complete list; adding a row requires updating this file.

| Connection | Purpose | When | Off switch |
|---|---|---|---|
| Update manifest and files | App updates (D132): `manifest.json` and its signature from the update source, then the patches and files the new version needs. By default Renegade's GitHub releases (D169): the latest release's manifest from github.com (`Circuit-Biscuit/renegade/releases/latest/download/`), and the files from that version's release (`releases/download/v<version>/`), each redirected by GitHub to release-assets.githubusercontent.com; a fork sets its own source in Settings. Through the engine's network, with no cookies | At the first page start after Renegade starts, then every 24 hours while it runs, and on Check now; files only in Automatic, or on Install | Settings › Updates › Off |
| Pack manifests and files | Data packs: each pack's manifest and signature, then the files that changed, from the public packs repository, raw.githubusercontent.com (`Circuit-Biscuit/renegade-packs`, its `main` branch; [updater.md](specs/updater.md#packs), D168). Through the engine's network, with no cookies | At start and every six hours while pages load | Settings › Shield › Packs (Update packs) |
| Filter list origins | The filter lists and host lists chosen in Settings › Shield, from their publishers as the `lists` pack names them (by default easylist.to, ublockorigin.github.io, pgl.yoyo.org and raw.githubusercontent.com, for StevenBlack's hosts; filters.adtidy.org, raw.githubusercontent.com or big.oisd.nl for the lists that are off by default), and, only when a publisher fails, the mirrors the pack names for that list (ublockorigin.pages.dev, cdn.jsdelivr.net, codeberg.org, raw.githubusercontent.com). Through the engine's network, with no cookies | At start and at most hourly while pages load, for a list past its `! Expires:` time (twelve hours at least): on a new profile's first start, every default list; every list that is on when the user presses Update now | Settings › Shield, per list |
| SponsorBlock API | A video's segments (sponsor reads, intros…): sponsor.ajay.app, as the `shield-core` pack's `sponsorblock.json` names it, asked for the first four hex characters of the SHA-256 of the video's id and nothing else; the video's own segments are picked out of the answer locally. Through the engine's network, with no cookies | Opening a video on YouTube (a page or an embed), at most once an hour for the same prefix: answers are kept in memory, never on disk | Settings › Shield › Sponsor segments in videos (Off) |
| Local AI server | AI features, on a model on this computer (Ollama, LM Studio…): loopback only, so nothing leaves the computer (D75) | Only when a feature runs, after the user picks it (first-run AI screen or Settings › AI) | Settings › AI (AI off) |
| Cloud AI provider | AI features, on the one provider the user gave an API key for, as the `models` pack names it: OpenAI (api.openai.com), Anthropic (api.anthropic.com), Google Gemini (generativelanguage.googleapis.com), Mistral (api.mistral.ai), Groq (api.groq.com), OpenRouter (openrouter.ai), xAI (api.x.ai), DeepSeek (api.deepseek.com), Together (api.together.xyz), Fireworks (api.fireworks.ai), or the address the user types (Azure OpenAI's own resource, any compatible server). HTTPS through the engine's network, with no cookies; the key in one header. Each kind of content (page snapshots, screenshots, tab titles, history) only after its own yes (D79) | Only when a feature runs, after the user chose this road | Settings › AI (another road, AI off, or forget the key); per kind of content, the consent |
| Ollama installer | The managed AI setup: the release of Ollama's Windows installer the `models` pack pins (github.com, and the GitHub host its download redirects to), checked against the pack's SHA-256 before it runs. Through the engine's network, with no cookies | Only when the user chooses "Set it up for me" (first-run AI screen or Settings › AI) and says yes to what it shows | Not used unless chosen; the other roads and "no AI" never contact it |
| Ollama's model registry | The managed setup's models, downloaded by Ollama itself (its registry, registry.ollama.ai) when Renegade asks it to pull them; Renegade sends nothing there itself | Setting up, and when the user changes a role's model in Settings › AI | Not used unless chosen; Ollama's other connections are Ollama's own settings |
| Chrome Web Store | Extensions from the store (D87): its update service, clients2.google.com, asked for a package by the extension's id and the engine's Chromium version, then the file it redirects to on clients2.googleusercontent.com; for updates, one request with each store extension's id and version. Through the engine's network, with no cookies | Installing: when the user adds a listing in Settings › Extensions. Updates: at the first page start after Renegade starts, then every 24 hours while it runs, only if an extension from the store is installed; the packages of newer versions follow | Settings › Extensions › Check for updates daily (on by default); without store extensions, nothing is sent |
| DNS-over-HTTPS resolver | Name resolution, encrypted, to the DNS server Windows already uses | When a page needs a name and that server offers DNS over HTTPS (Chromium's automatic mode) | Settings › Privacy › Secure DNS (on by default) |
| Proxy auto-detection (WPAD) | Finding a proxy, as Windows is set up | At start and when the network changes, while Windows' "Automatically detect settings" is on (its default): asks the local DHCP server and looks up `wpad` on the local network | That Windows setting (Settings › Network › Proxy) |
| Upkeep's checks | Whether a site's AI fix still works (D148): the site's latest page (or its home page) loaded in a hidden view, in the persona the user visited it in, with that persona's cookies, as a visit of the user's would be; a drifted fix may then be written again by the AI, as Settings › AI › Fix sites again without asking allows | At most once a day for each site with an AI fix that the user did not visit that day, while the user has been away for 5 minutes and the computer is not on battery; **off by default** | Settings › AI › Check site fixes while you're away |
| On-device translator's files | Page translation on this computer (D177): Bergamot's engine and a language pair's model files, from the addresses the `translate` pack names (Renegade's copy of Mozilla's files, a release of the packs repository on GitHub, D178), checked against the pack's hashes. Through the engine's network, with no cookies; nothing of the page is sent | The first time a page in that language is translated on this computer; once per file | Settings › Languages › Translate on this computer |
| Search suggestions | What is typed in the address bar, when it is not an address, to the chosen search engine's suggestion address (the `search` pack), with no cookies | Typing, **off by default** | Settings › Search engine |
| Breach check (k-anonymity range query) | Password health: api.pwnedpasswords.com (Have I Been Pwned), asked for the first five hex characters of each saved password's SHA-1 and nothing else; whether the rest of the hash is in the answer is found locally (D64). Through the engine's network, with no cookies | When the user presses Check passwords in Settings › Vault with the check on, **off by default**: one query per distinct prefix | Settings › Vault (Also check them against passwords known from breaches) |

Everything Chromium would send by itself is switched off (`crates/renegade-engine-cef/src/quiet.rs`, D20), and an idle capture proves it before every release (`tests/platform/`):

- **Switches:** `--disable-background-networking` (Safe Browsing list updates, variations, the translate language list and other background fetches), `--component-updater=url-source=http://127.0.0.1:9/` (the component updater: every component registers and loads what is on disk, like the `crlset` pack's CRLSet, but its update checks ask a closed port on the same machine, D150), `--disable-domain-reliability`.
- **Features off:** Cast discovery (`MediaRouter` and its providers: no mDNS, no SSDP, no connections to Cast devices), Google's AI mode eligibility check, the preconnect to the default search engine, network time, optimization hints, the translate ranker, autofill server predictions. Features given with `--disable-features` on the command line are kept.
- **Preferences off,** on every request context: Safe Browsing and translation; Chromium's password manager with its leak check (hashed logins to Google), and its address and card autofill (D90).
- **Spellcheck** uses Windows' own spell checker: no dictionary is downloaded.
- **Logs:** Chromium's own log, which records page console output and its URLs, is not written unless `RENEGADE_LOG` is debug (§10): its file is the null device, and page console messages are marked handled so nothing logs them. (In a few runs some media warnings, with no address in them, still reached an otherwise empty `chrome_debug.log` from a process not yet identified.)

What that costs, for now:

- **Widevine (D36):** it comes only through the component updater, so DRM video (most paid streaming) does not play until M12 lets that one component through, once the user allows it.
- **Chromium's translation and Safe Browsing** stay off; their replacements are Renegade's own page translator (D177) and Shield's lists (M2).
- **Extension updates** take Renegade's own path (D87): `--disable-background-networking` stops the Web Store updater too.

Phishing and malware protection is replaced by local blocklists in the `lists` pack. Certificate revocation data (Chromium's CRLSet) comes as the `crlset` pack, never from Google (D150); the first page of a start may load before Chromium has applied it.

**Renegade has no telemetry.** No analytics, no crash upload, no usage pings, no install counter.

## 13. Security model in brief

Full policy in [../SECURITY.md](../SECURITY.md).

- **Web content is hostile.** It cannot reach `renegade://`, the bridge, the vault or other personas.
- **Page content is untrusted input to the AI.** Model output never becomes code. It becomes a recipe in a declarative format, validated, scoped to the site it came from, with no operation that can send data anywhere. See [specs/recipes.md](specs/recipes.md).
- **Updates and packs are signed** with Ed25519 keys; the public keys are compiled in. A bad signature means the file is discarded.
- **Secrets stay in the OS keystore:** vault key, API keys. Never in SQLite in the clear, never in logs.
- **Injected scripts are a liability.** Each one must be small, auditable, and unable to be turned against the user by the page (no page-reachable privileged functions).

## 14. Platforms

| Platform | Engine | Status |
|---|---|---|
| Windows x64 | CEF | First target |
| macOS (Apple Silicon, Intel) | CEF | M11 |
| Linux x64 | CEF | M11 |
| Android | GeckoView (D151, [S11](spikes/S11-android-engine.md)) | M13 |
| iOS | WKWebView, iOS 18.4 and later (D153, [S12](spikes/S12-ios-engine.md)) | After Android |

Every feature crate is engine-free Rust, so mobile reuses Shield, recipes, personas, nav, vault, AI and packs through a thin FFI layer, `renegade-ffi` (UniFFI, D151). On Android, GeckoView's built-in WebExtension gives Shield its interception (blocking `webRequest`, response body filters, main-world scripts at document start) and each persona is a `contextId`. What Android loses is WebGPU, until Gecko ships it there, and Chrome Web Store extensions (addons.mozilla.org instead). On iOS, where every browser must use WebKit, Shield is content rule lists converted from the filter lists, a built-in web extension's `declarativeNetRequest` for stand-ins and rewrites, and document-start user scripts; each persona is a `WKWebsiteDataStore`. What iOS loses is response body filtering: scriptlets in the page do that work there (D153).

## 15. Glossary

| Term | Meaning |
|---|---|
| **Shield** | The blocking pipeline: ads, trackers, cookie banners, sponsored content |
| **Layer 1–6** | The six escalating ad-blocking stages in [specs/shield.md](specs/shield.md) |
| **Ledger** | Per-page record of every action Shield took |
| **Ladder** | The ordered list of milder variants for a blocking action |
| **Verifier** | The component that checks a page still works after blocking and adjusts |
| **Recipe** | A per-site bundle of declarative fixes, stored locally |
| **Forge** | AI writing a recipe for a site (layer 4) |
| **Reforge** | AI-built clean view of a site (layer 5) |
| **Pack** | Signed data bundle updated independently of the app |
| **Persona** | One isolated identity: its own cookies and storage, its own fictional identity and fingerprint |
| **Burner** | A persona that lives in memory and is destroyed with its last tab |
| **Truth mode** | Per-site switch that gives a site real device data |
| **Trail** | A tree of tabs that grew from one starting tab |
| **Shelf** | Where closed and stale tabs go; searchable and restorable |
| **Session** | A saved, named set of tabs |
| **Triage** | The assistant that proposes tab groups and clean-ups |
| **Scrub** | One-click clearing of a site's cache and storage |
| **Vault** | Encrypted passwords and saved info |
| **Nudge** | The make-internet-free-again prompt on certain sites |
