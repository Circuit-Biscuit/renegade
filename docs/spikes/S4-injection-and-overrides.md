# S4: Injection and overrides

> Milestone M0 spike. Code: [`spikes/src/s4.rs`](../../spikes/src/s4.rs), [`spikes/src/cdp.rs`](../../spikes/src/cdp.rs), pages `spikes/src/pages/s4*`. Run: `cargo run -- --spike=s4 [--forward] [--creep]` from `spikes/`.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31` (Chromium 156), November 2026.

## Result

**Works for frames. Works for workers only by combining two mechanisms, and identity overrides have holes in workers that script injection cannot fully close.**

- A script can be run before any page script, in the main world, in every kind of frame. The renderer-process hook is the solid way.
- DevTools `Emulation` overrides work through the browser host and are undetectable where they apply. They apply to the page's own process only, unless they are forwarded by hand to every child target.
- Shared workers cannot be reached by the DevTools route at all. Every worker keeps the real `navigator.platform`. A service worker keeps the real `navigator.userAgent`.

## How it was tested

The probe page records, as the first statement of each context's first script, which injected markers are already present, and then what the identity APIs answer. Contexts: main frame, same-origin iframe, cross-site iframe (another renderer process), `srcdoc` iframe, an `about:blank` iframe read in the same task that created it, dedicated worker, worker from a `blob:` URL, shared worker, service worker, and a worker started inside each iframe. The server records the headers of every request, tagged by who made it.

The overrides use deliberately odd values (a Linux user agent with version 199, Swedish, Auckland time, 6 cores, a 1234 × 777 screen) so each answer shows at once whether it was overridden.

## Injection

Four mechanisms ran together, each setting its own marker.

| Context | Renderer hook | DevTools new-document script | DevTools worker pause | Filter prepends to script |
|---|---|---|---|---|
| Main frame | ✅ | ✅ | | |
| Same-origin iframe | ✅ | ✅ | | |
| Cross-site iframe (other process) | ✅ | ✅ after re-registering on its target | | |
| `srcdoc` iframe | ✅ | ✅ | | |
| `about:blank` iframe, read synchronously | ✅ | ✅ | | |
| Dedicated worker | | | ✅ | ✅ |
| Worker from a `blob:` URL | | | ✅ | ❌ never passes the network |
| Shared worker | | | ❌ not attachable | ✅ |
| Service worker | | | ✅ | ❌ its script is invisible to handlers |

In every ✅ frame case the marker was set while `document.readyState` was `loading` and `document.documentElement` did not exist yet: genuinely before parsing.

### 1. Renderer hook (frames): the one to use

- Browser process: put the script into a `DictionaryValue` and pass it as `extra_info` to `browser_view_create`.
- Renderer process: `App::render_process_handler` → `RenderProcessHandler::on_browser_created(browser, extra_info)` receives it (also in the separate process of a cross-site iframe). Keep it by `Browser::identifier()`.
- `RenderProcessHandler::on_context_created(browser, frame, context)` → `V8Context::eval(code, script_url, start_line, &mut value, &mut exception)`.

It needs the `App` to be passed to `execute_process`, so that child processes have the handler. No races were seen: it also covers the synchronous `about:blank` case, which is the classic way around injected scripts.

Limits: main world only (CEF exposes no isolated worlds here); no callback for workers; `extra_info` is fixed when the browser is created, so data that differs per site has to reach the renderer some other way (see "Open points").

### 2. DevTools `Page.addScriptToEvaluateOnNewDocument` (frames)

Works, with conditions that make it the second choice:

- **`Page.enable` must have succeeded first.** Without it the call still answers "ok" and the script does not run in the main frame.
- It has to be registered before the navigation starts, so the browser must be created on `about:blank`, configured, then navigated.
- A cross-site iframe is a separate DevTools target. It needs `Target.setAutoAttach { autoAttach, waitForDebuggerOnStart, flatten }`, then on each `Target.attachedToTarget` the same registration again in that session, then `Runtime.runIfWaitingForDebugger`.

Its advantage: it accepts a `worldName`, which is the route to isolated-world content agents. Not tested.

### 3. DevTools worker pause (workers)

With auto-attach and `waitForDebuggerOnStart`, each worker target arrives paused. `Runtime.evaluate` in its session, then `Runtime.runIfWaitingForDebugger`, runs our script before the worker's first statement. Reaches dedicated workers (also `blob:` ones, also inside cross-site iframes through the nested session) and the page's service worker. **Shared workers never appear as targets** of the page.

Every worker start waits for a round trip to the browser process UI thread.

### 4. Response filter that prepends to worker scripts (workers)

A `ResponseFilter` on requests whose `Request::resource_type()` is `ResourceType::WORKER` or `SHARED_WORKER` writes our script before the body. Reaches dedicated and shared workers. Misses `blob:` workers (no request) and, unexpectedly, **the service worker's main script: that fetch reaches no CEF handler at all**, neither the `Client`'s nor the `RequestContextHandler`'s. Also wrong for module workers, whose imports run before the module body.

**Together, 3 and 4 cover all four worker kinds**, except a shared worker made from a `blob:` URL.

## Who sees which request

Found while testing mechanism 4, and important for Shield:

| Request | `Client` → `RequestHandler` | `RequestContextHandler` |
|---|---|---|
| From a page, an iframe or a dedicated worker | ✅ (with browser and frame) | ✅ if the client's returned `None` |
| Shared worker script | ✅ | |
| From inside a shared worker (`importScripts`, `fetch`) | ❌ | ✅ with **no browser** |
| From inside a service worker | ❌ | ✅ with **no browser** |
| The service worker's own script | ❌ | ❌ |

So request rules must be installed with `RequestContextHandler::resource_request_handler` (one per persona context, which suits personas anyway) and must work when `browser` and `frame` are `None`. The service worker script itself cannot be blocked or rewritten by a handler; everything it later requests can.

## Overrides

Applied with DevTools methods through the browser host. Two ways to send, both work:

- `BrowserHost::execute_dev_tools_method(message_id, method, params: DictionaryValue)`;
- `BrowserHost::send_dev_tools_message(json_bytes)`, which also carries a `sessionId` for child targets. The spike uses this one.

Answers and events come to `BrowserHost::add_dev_tools_message_observer` → `DevToolsMessageObserver::on_dev_tools_message` (keep the returned `Registration` alive). All of it on the UI thread.

Methods used, all accepted on the page target: `Emulation.setUserAgentOverride` (with `userAgentMetadata`, `acceptLanguage`, `platform`), `Emulation.setLocaleOverride`, `Emulation.setTimezoneOverride`, `Emulation.setGeolocationOverride`, `Emulation.setHardwareConcurrencyOverride`, `Emulation.setDeviceMetricsOverride` (`screenWidth`, `screenHeight`).

### What each context answered

"page only": overrides sent to the page target. "forwarded": the same overrides sent again to every auto-attached child target.

| Context | User agent | Client hints | `navigator.platform` | Languages | Locale, time zone | Cores |
|---|---|---|---|---|---|---|
| Main frame, same-origin iframe | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Cross-site iframe, page only | ❌ real | ❌ real | ❌ real | ❌ real | ❌ real | ❌ real |
| Cross-site iframe, forwarded | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Dedicated / blob worker, page only | ✅ | ✅ | ❌ real | ❌ real | ✅ | ❌ real |
| Dedicated / blob worker, forwarded | ✅ | ✅ | **❌ real** | ✅ | ✅ | ✅ |
| Service worker, page only | ❌ real | ❌ real | ❌ real | ❌ real | ✅ | ❌ real |
| Service worker, forwarded | **❌ real** | ✅ | **❌ real** | ✅ | ✅ | ✅ |
| Shared worker, either | **❌ real** | **❌ real** | **❌ real** | **❌ real** | ✅ | **❌ real** |

Locale and time zone are set for the whole renderer process, which is why workers in the page's process get them for free and a cross-site iframe (another process) does not.

Request headers follow the same pattern. Navigations (including the cross-site iframe's document) and the page's own requests carry the overridden `User-Agent`, `Sec-CH-UA*` and `Accept-Language`. Without forwarding, requests made from inside workers carry the real `Accept-Language`, and everything from a cross-site iframe's scripts is real. With forwarding all of those are fixed; **the service worker script fetch and everything from a shared worker stay real**.

Also confirmed:

- **Geolocation**: the page got exactly the override coordinates. The permission question came to `PermissionHandler::on_show_permission_prompt` (permission bit `0x100`), where the spike answered `callback.cont(PermissionRequestResult::ACCEPT)`. So Renegade can show its own prompt, in Chrome style too.
- **Screen**: `screen.width × height` and `availWidth × availHeight` report the override. `devicePixelRatio` is left alone when `deviceScaleFactor` is 0.
- Date and number formatting follow the locale and zone override (`toString()`, `toLocaleString()`).
- Errors when forwarding to workers, all harmless: `setLocaleOverride` "Another locale override is already in effect", `setGeolocationOverride` not found, `setDeviceMetricsOverride` pages only (and top-level targets only for iframes).

## What a fingerprinting page can still detect

From the local probe and one run of a public fingerprinting test page (CreepJS) with the overrides forwarded.

**Contradictions created by overriding** (worse than not overriding at all):

1. `navigator.platform` in any worker is the real one while the window reports the override.
2. A service worker reports the real `navigator.userAgent`; the test page reads it there and compares.
3. A shared worker reports everything real.
4. A user-agent version that does not match the engine: the test page dates the browser from its feature set, whatever the string says.
5. `acceptLanguage` with q-values (`"sv-SE,sv;q=0.9"`) is taken literally: `navigator.languages` becomes `["sv-SE", "sv;q=0.9"]` and the header gets `;q=0.9;q=0.9`. Pass a plain list (`"sv-SE,sv"`).
6. A screen override smaller than the window.
7. The first request of a service worker script goes out with the real user agent and language.

**Not touched by `Emulation` at all** (the job of the document-start script, layer 2 in [personas.md](../specs/personas.md)): WebGL and WebGPU vendor and renderer strings (also readable from workers), canvas, audio, DOMRect and SVG measurements, installed fonts, speech-synthesis voices (which reveal the real system language), `deviceMemory`, touch points, battery, network information, storage quota, media devices.

**Not a fingerprint but a leak**: WebRTC gave the test page the machine's public address through STUN. That is Shield's WebRTC policy (M2), and nothing in this spike changes it.

Reassuring: `navigator.webdriver` is `false` with DevTools attached; the test page scored 0% "headless" and 0% "stealth" (and 25% on its looser "like headless" heuristic, cause not investigated).

**The default is already good.** Without any override the engine's user agent is the ordinary Chrome one (`… Chrome/156.0.0.0 Safari/537.36`), with no "CEF" or product name in it. Only the client-hint brand list differs from Chrome (it lists Chromium, not Google Chrome). Since the spec wants "current stable Chrome, same for everyone", the safest plan is to leave the user-agent string alone, or set it once for the whole engine (`Settings.user_agent`), and never override it per page.

## Surprises

1. `Page.addScriptToEvaluateOnNewDocument` silently does nothing for the main frame unless `Page.enable` succeeded.
2. **Message ids clash.** `execute_dev_tools_method` with id `0` numbers its messages itself from 1. A hand-numbered `send_dev_tools_message` using the same number is rejected with "Duplicate `id` in protocol request". Use one numbering.
3. Sending from inside the observer callback is forbidden (see [S2](S2-network-control.md), surprise 3).
4. The service worker script fetch is invisible to request handlers.
5. `Emulation` overrides stop at process boundaries; nothing is inherited by cross-site iframes.
6. `extra_info` does reach the renderer process of a cross-site iframe, so one script per browser covers all its frames.

## Found in M2: the page agent

Shield's layer 2 built the renderer hook into the browser (`crates/renegade-engine-cef/src/agent.rs`): one script, Shield's page agent, run in every `http` and `https` frame of every tab, with a channel to the app. Checked with `cef` `156.7.0+156.0.31`, a debug build, on a news site and a local page.

- **The script can talk to the app.** `on_context_created` evaluates the script, which is an expression giving a function; the hook calls it (`execute_function_with_context`) with a native function made by `v8_value_create_function` and a `V8Handler`, and keeps the function it returns. The native function sends a process message to the browser process (`Frame::send_process_message(BROWSER)`, from `v8_context_get_current_context().frame()`); `Client::on_process_message_received` gets it on the UI thread; the answer goes back with `Frame::send_process_message(RENDERER)`, and `RenderProcessHandler::on_process_message_received` calls the kept function with it. The page's scripts never see the native function: it is an argument, not a global.
- **But a round trip is slow while a page loads.** The agent asked 20 to 80 ms after the response began; the browser process got the message 40 to 430 ms later, and the answer took another 10 to 100 ms to reach the page. The page had painted first in most loads (first paint at 200 to 600 ms). The message waits for the browser's busy UI thread, and the answer for the renderer's main thread, which runs the page's scripts. So nothing that must apply before the first paint can be asked for.
- **What is in `extra_info` is there at once.** The agent's data (the generic rules, about 25 KB) travels with the script; a page's first script, in its `<head>`, already saw the agent's stylesheet with its 612 rules, before `<body>` existed.
- **`document.adoptedStyleSheets` can be set at context creation**, before `<html>` exists, and applies from the first element on.
- **A computed style names the rule that hid an element:** a rule that also sets `counter-reset: renegade-shield 6` reads back as exactly that from `getComputedStyle(element).counterReset`, on the element and not its children.
- A covered window is "hidden" to Chromium (`document.visibilityState`), which then neither paints nor records paint timing: measure with `--disable-features=CalculateNativeWinOcclusion` and the window in view.
- **A page's content security policy does not govern what the engine evaluates.** The agent's `load(name)` runs a library (autoconsent, about 700 KB) with `V8Context::eval` from a native function: on a page served with `default-src 'none'; script-src 'self'` (no `eval`, no inline script), Cookie Monster loaded and refused the banner. Loading took 1 to 4 ms in a page; the library's text stays in each renderer process once, from the first tab's `extra_info`.

- **A message to a frame arrives before the reload that follows it.** Shield's pause sends the page state to every frame (`Frame::send_process_message(RENDERER)`) and then reloads the tab: the reloaded document's renderer hook already had the new state, every time (example.com, set-constant on and off, M2 slice 9a). A renderer process started later for an older tab gets only the tab's `extra_info`, so the state is sent again as each document starts.
- **The renderer process has no log.** The app's logger is set up in the browser process; a `warn!` in the renderer hook goes nowhere. Debug renderer-side code by running its output in the page over DevTools.

## Found in M3: per-site values and workers

Spike S4 run again for M3's third task (`cargo run -- --spike=s4 [--no-attach]` from `spikes/`; the probe now records, in the renderer hook, what the renderer knows about where each frame is, and how long every frame and worker takes to start). Checked with `cef` `156.7.0+156.0.31`, a debug build, on the local probe page.

**Where a frame is, as the renderer hook sees it**, when the frame's context is created and before any of its scripts:

| Frame | `frame.url()` | `browser.main_frame()` | `frame.parent()` | `location.ancestorOrigins` |
|---|---|---|---|---|
| Main frame | the page | the page | none | empty |
| Same-origin iframe | its document | the page | the page | the page's origin |
| Cross-site iframe (its own process) | its document | **none** | **none** | the page's origin |
| The same with `referrerpolicy="no-referrer"` | its document | none | none | the page's origin (not masked in Chromium 156) |
| `srcdoc` iframe | `about:srcdoc` | the page | the page | the page's origin |
| `about:blank` iframe read in the task that made it | `about:blank` | the page | the page | the page's origin |

So in a cross-site iframe's own process the renderer has no frame object for the tab's page: `main_frame()` and `parent()` are empty. What it does have is `location.ancestorOrigins`, which the hook can evaluate in the new context (`V8Context::eval`, before the page's scripts) and whose last entry is the top page's origin. The renderer can therefore name the top-level site of every frame it runs in. (M2's page script passes `page` as the main frame's URL, which is empty in such a process: Shield's pause on a site then does not reach the scriptlets of that site's cross-site frames, which are checked against their own site. A small gap of M2's; identity layer 2 builds the same top-site lookup and fixes it.)

**Module workers** are reached by both worker routes: a script evaluated while the worker is paused at start ran before the module's imports, and the response filter on `WORKER` requests also saw the imported module (a worker's static imports are `WORKER` requests too), so its prepended line ran first there as well.

**What the DevTools pause costs.** Every worker and cross-site iframe target is held at start until the browser process answers. Three runs each, milliseconds from creating the frame or worker to its first message (the page otherwise idle):

| | Auto-attach, paused | No auto-attach |
|---|---|---|
| Dedicated worker | 13, 22, 14 | 12, 15, 15 |
| `blob:` worker | 9, 13, 10 | 8, 9, 9 |
| Module worker | 13, 23, 9 | 10, 12, 9 |
| Cross-site iframe (with a worker of its own) | 53, 72, 77 | 52, 56, 55 |
| The same, `no-referrer` | 24, 45, 47 | 27, 25, 27 |

About 0 to 20 ms a target on an idle page. The pause waits for the browser's UI thread, which a busy page keeps busy (the agent's round trips took 50 to 500 ms while a news site loaded, "Found in M2"), so on a heavy page a worker may wait longer. Not measured on one.

What this settles: [D41](../DECISIONS.md) (per-site values are derived in the renderer, keyed by the top-level site; workers get theirs through the DevTools pause, shared workers through the body filter), which resolves O15.

### Found building identity layer 2

- **Secure-context features arrive after the hook.** In the renderer hook (`on_context_created`) of a secure page, `GPUAdapterInfo`, `queryLocalFonts` and `BatteryManager` are `undefined` (`isSecureContext` is already true; `OffscreenCanvas`, WebGL, `AudioBuffer` and `NetworkInformation` are there). Chromium installs them right after. A microtask queued from the hook ran before that in a page's main frame (CEF's `V8Context::eval` runs microtasks when it returns), but after it in a blank frame made by a running script. A `MutationObserver` on the document, set up in the hook, is called back after it and before the page's first script.
- **A worker held at start lacks them too**: `Runtime.evaluate` there patched canvas and WebGL but not WebGPU. `Debugger.enable` with `Debugger.setInstrumentationBreakpoint` (`beforeScriptExecution`) stops the worker before its first script, where they exist; `Runtime.evaluate` at that pause, then `Debugger.resume` and `Debugger.disable`. A worker answered in 7 to 9 ms this way, 4 to 6 ms with only the start pause (debug build, page in front, idle).
- **Evaluating more at the start pause can hang.** A diagnostic line evaluated in a worker held at start, reading `isSecureContext`, `location.href` and the `typeof` of several interfaces, hung the worker and its page (no CPU, DevTools unanswered). Not pinned down; nothing is evaluated there now.
- **A cross-site frame's own process finds its top page** through `location.ancestorOrigins` (read in the hook, before the page's scripts): its identity answers matched the page's.
- **WebGL's unmasked names need the extension**: without `getExtension('WEBGL_debug_renderer_info')`, `getParameter(UNMASKED_RENDERER_WEBGL)` returns `null`, as in Chrome; the script replaces only a string.

## Open points for M3

- ~~**Per-site values at document start.**~~ Settled by D41, above ("Found in M3").
- ~~**Worker gaps**~~ Settled by D41: the gaps left are a shared worker made from a `blob:` URL, the real `navigator.platform` in workers and the service worker's real user agent string, all accepted until M12.
- Isolated worlds for content agents: `worldName` on the DevTools call, or `Page.createIsolatedWorld`. Not tested.
- Whether opening the real DevTools window on a tab disturbs our own DevTools session. Not tested.
